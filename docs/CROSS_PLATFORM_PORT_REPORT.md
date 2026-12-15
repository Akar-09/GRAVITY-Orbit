# GRAVITY Orbit `v1.3.0-rc2-fix4` — Cross-Platform Port & Native Build Status Report

**Product**: GRAVITY — Intelligent Storage Detective (*"Every gigabyte has a story."*)  
**Milestone Version**: `1.3.0` (Candidate `v1.3.0-rc2-fix4`, continuing from local checkpoint `2d1fcb0` / GitHub CI branch commit `8c294e4`)  
**Local Branch**: `feature/v1.3.0-cross-platform` (branched from the untouched Windows `v1.2.1-rc3` safety checkpoint `3a13015` on `hotfix/v1.2.1-file-deletion-safety`)  
**Approved CI Build Branch**: [`ci/v1.3.0-rc2-native`](https://github.com/Akar-09/GRAVITY-Orbit/tree/ci/v1.3.0-rc2-native) on `https://github.com/Akar-09/GRAVITY-Orbit` (`main`, release tags, and public downloads remain untouched)  
**Signing & Publishing Status**: **`UNSIGNED`** *(explicitly labeled unsigned candidate builds; signing, tagging, and public GitHub release publishing remain separate and paused)*

---

## 1. Executive Summary & Current Gate Status

1. **All Local Code, CI Workflow & Unix Filesystem Correctness Fixes Completed**:
   - **Supported Native CI Runners (`.github/workflows/ci-build.yml`)**: Uses supported native **`ubuntu-24.04`** (`.deb`), native **`fedora:44`** container build + test (`.rpm`), **`macos-15`** (`arm64` / `aarch64-apple-darwin`), and **`macos-15-intel`** (`x86_64` / `x86_64-apple-darwin`), executing native `cargo test` on all architectures with `uname -m` verification and removing overriding `bundle.linux.deb.depends` in `src-tauri/tauri.conf.json` so Tauri auto-generates exact shared-library dependencies.
   - **Packaged App Launch, Clean Shutdown, Uninstall & Reinstall Checks**: Every Linux (`.deb` / `.rpm`) and macOS (`.dmg`) CI job verifies binary architecture (`file` / `lipo -archs`), shared libraries (`ldd` failing on `not found`), desktop entries (`desktop-file-validate`), signing status (`codesign -dv`), non-root packaged launch under isolated `GRAVITY_APP_DATA_DIR`, fresh `startup.ready` (`GRAVITY backend initialization complete`) line count increment, clean `--shutdown-existing` exit, uninstall data preservation (`gravity.db` + sentinel), and reinstall relaunch.
   - **Targeted Unix Filesystem & Safety Hardening**: Anchored component-by-component `openat(..., O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)` traversal (`UnixScanSessionReader`), scan-start mount snapshots catching same-device bind mounts and Btrfs subvolumes without per-dir mount enumeration, `(st_dev, st_ino)` cycle guard, per-volume `is_case_sensitive` (`pathconf(mount, _PC_CASE_SENSITIVE)` + `ATTR_VOL_NAME = 0x0000_2000` on macOS), collision-free non-UTF-8 Linux name encoding with fail-closed safety rejection, and strict read-only fail-closed destructive gating on Linux and macOS.
2. **Hosted Native CI Progress (`ci/v1.3.0-rc2-native`)**:
   - The owner approved the public CI build branch [`ci/v1.3.0-rc2-native`](https://github.com/Akar-09/GRAVITY-Orbit/tree/ci/v1.3.0-rc2-native), leaving `main`, tags, and public releases unchanged.
   - In [run `49658205226`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49658205226) (Fix 3, commit `8c294e4`), **Windows x64 passed completely** (`53/53` frontend tests, `93/93` Rust tests, `1` benchmark ignored) and uploaded the unsigned Windows artifact [`16937070517`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49658205226/artifacts/16937070517).
   - **Ubuntu 24.04**, **Fedora 44**, **macOS 15 Apple Silicon**, and **macOS 15 Intel** all passed `53/53` frontend tests and **`cargo clippy --all-targets -- -D warnings` with zero warnings**! Ubuntu and Fedora each passed `60` Rust library tests (macOS Intel and Apple Silicon each passed `59`, reflecting the 1 Linux-only non-UTF-8 test), failing only the same four Windows-path test assertions (`safety_policy.rs` and `tree_index.rs`) before `unix_native_smoke` and packaging ran. **No DEB, RPM, or DMG installer has been produced yet.** Fix 4 resolves all four Windows-path assertions and adds an explicit `unix_native_smoke` invocation to the CI jobs.

---

## 2. Architecture & Targeted `v1.3.0-rc2` Hardening Summary

| Area | `v1.3.0` (`c8912bd`) Baseline | `v1.3.0-rc2` → `fix2` Hardening & Corrections |
| --- | --- | --- |
| **CI Runners & Native Packaging (`.github/workflows/ci-build.yml`)** | Retired `macos-14`, EOL `fedora:41` test-only of Ubuntu RPM, deprecated `ubuntu-22.04`, DMG mount / package inspect only | Supported **`ubuntu-24.04`** (`.deb`), native **`fedora:44`** container build + test (`.rpm`), **`macos-15`** (`arm64`) & **`macos-15-intel`** (`x86_64`) native `cargo test` + `.dmg`, fresh-count `startup.ready` launch check on install and reinstall, dynamic `Package`/`NAME`/`CFBundleExecutable` lookups, `--shutdown-existing` clean exit, and uninstall data-preservation check |
| **Unix Directory Traversal (`unix_fs.rs`)** | Full-path `open(O_NOFOLLOW)` (only leaf protected) + per-directory `list_volumes()` boundary lookup | `UnixScanSessionReader` anchored `OwnedFd` at `mount_root` with component-by-component `openat(O_RDONLY \| O_DIRECTORY \| O_NOFOLLOW \| O_CLOEXEC)`, `ENOTDIR` symlink disambiguation, scan-start mount snapshot (`nested_mount_paths`, catching same-device bind mounts & nested Btrfs subvolumes in $O(1)$), and `(st_dev, st_ino)` cycle guard |
| **Case Sensitivity & Non-UTF-8 (`domain/platform.rs`, `macos_drives.rs`, `diff_engine.rs`, `manualDeleteStore.ts`)** | Fixed OS-wide macOS case folding; lossy `to_string_lossy()` (`\u{FFFD}`) could collapse distinct non-UTF-8 Linux names | Per-volume `is_case_sensitive` (`pathconf(mount, _PC_CASE_SENSITIVE)` on macOS; filesystem-aware on Linux), POSIX case-preserving snapshot diffs, `ATTR_VOL_NAME = 0x0000_2000` fix on macOS, and lossless collision-free hex encoding (`\u{E000}raw:`) for non-UTF-8 Linux names with fail-closed action refusal |
| **Unix Safety & Fail-Closed Destructive Gate (`safety_policy.rs`, `unix_cleanup_fs.rs`, `unix_safety_env.rs`, `coordinator.rs`)** | `supports_verified_* = false` on Linux/macOS; `verify_no_reparse_ancestors` walked full paths | Preserves all `v1.2.1-rc3` Windows guarantees; upgrades `unix_cleanup_fs.rs::verify_no_reparse_ancestors` to anchored `openat(O_NOFOLLOW)`, keeps MSRV `1.77.2` compliance (`match best.as_ref()`), flattens optional personal-folder lookups, and keeps Linux/macOS destructive deletion and Quarantine disabled fail-closed in backend and UI |
| **Containerized Native Smoke (`tests/unix_native_smoke.rs`)** | Expected real local `/` mount unconditionally | Inspects `/proc/self/mountinfo` on Linux: asserts `/` capacity positively on real local roots (e.g., Ubuntu 24.04) and verifies virtual `overlay` exclusion inside containers (e.g., Fedora 44) without ever exposing virtual filesystems to users; keeps full real scan, persistence, restart diff, and fail-closed cleanup tests on every Unix runner |

---

## 3. Truthful Compatibility & Verification Matrix

> [!IMPORTANT]
> **No Untested OS Claims**: GRAVITY does **not** claim macOS 11+ compatibility or untested Linux distributions, and a Windows-only local check cannot verify Unix code behind `#[cfg(unix)]`, `#[cfg(target_os = "linux")]`, or `#[cfg(target_os = "macos")]`. Linux `.deb`/`.rpm` and macOS `.dmg` packages will only be reported as available after the actual files are built and launch-verified by native CI jobs.

| Target OS & Baseline | Arch | Artifact | Signing Status | Native CI Status (as of Run `49658205226`) | Next CI Run Verification Scope (`fix4`) | Destructive Mode |
| --- | --- | --- | --- | --- | --- | --- |
| **Windows 10 / 11** | `x86_64` | `GRAVITY_1.3.0_windows_x64-setup-UNSIGNED.exe` & `GRAVITY_1.3.0_windows_x64-UNSIGNED.zip` | `UNSIGNED` | **Verified natively** (local Windows + CI run `49658205226`: `53/53` Vitest, `93/93` Rust, `1` benchmark ignored, artifact [`16937070517`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49658205226/artifacts/16937070517)) | Re-verify full Windows gates (`94/94` Rust) & NSIS/portable build | **Enabled** (`v1.2.1-rc3` exclusive-handle verified) |
| **Linux Ubuntu 24.04 LTS** | `amd64` (`x86_64`) | `GRAVITY_1.3.0_linux_amd64-UNSIGNED.deb` *(not yet built)* | `UNSIGNED` | Passed `53/53` Vitest, Clippy (`0` warnings), and `60/64` Rust lib tests; failed 4 Windows-path assertions fixed in `fix4` | Full Rust lib suite + `--test unix_native_smoke`, `.deb` build, `apt` install, `ldd`, desktop entry, Xvfb launch, clean shutdown, remove & reinstall | **Read-only fail-closed** |
| **Linux Fedora 44** | `x86_64` | `GRAVITY_1.3.0_linux_x86_64-UNSIGNED.rpm` *(not yet built)* | `UNSIGNED` | Passed `53/53` Vitest, Clippy (`0` warnings), and `60/64` Rust lib tests; failed 4 Windows-path assertions fixed in `fix4` | Full Rust lib suite + `--test unix_native_smoke` (incl. `overlay` exclusion), `.rpm` build, `dnf` install, `ldd`, desktop entry, non-root Xvfb launch, clean shutdown, remove & reinstall | **Read-only fail-closed** |
| **macOS 15 (Apple Silicon)** | `arm64` | `GRAVITY_1.3.0_macos_arm64-UNSIGNED.dmg` *(not yet built)* | `UNSIGNED` *(controlled testing only)* | Passed `53/53` Vitest, Clippy (`0` warnings), and `59/63` Rust lib tests; failed 4 Windows-path assertions fixed in `fix4` | Full Rust lib suite + `--test unix_native_smoke`, `.app`/`.dmg` build, `lipo`, `codesign -dv`, DMG install, native launch, clean shutdown, remove & reinstall | **Read-only fail-closed** |
| **macOS 15 (Intel)** | `x86_64` | `GRAVITY_1.3.0_macos_x64-UNSIGNED.dmg` *(not yet built)* | `UNSIGNED` *(controlled testing only)* | Passed `53/53` Vitest, Clippy (`0` warnings), and `59/63` Rust lib tests; failed 4 Windows-path assertions fixed in `fix4` | Full Rust lib suite + `--test unix_native_smoke`, `.app`/`.dmg` build, `lipo`, `codesign -dv`, DMG install, native launch, clean shutdown, remove & reinstall | **Read-only fail-closed** |

---

## 4. Quality Gates Executed Locally on Windows x64 (`PASS` for `v1.3.0-rc2-fix4`)

*(Note: Local checks execute on Windows 10/11 `x64` and verify shared frontend/Rust code and Windows-native providers; Unix-conditional Rust code under `#[cfg(unix)]`, `#[cfg(target_os = "linux")]`, and `#[cfg(target_os = "macos")]` requires native Linux and macOS CI execution.)*

| Gate | Platform Verified | Command | Result |
| --- | --- | --- | --- |
| **TypeScript Strict Check** | Shared frontend (on Windows x64) | `npm run typecheck` | **PASS** (`0` errors) |
| **ESLint Check** | Shared frontend (on Windows x64) | `npm run lint` | **PASS** (`0` errors, `0` warnings) |
| **Vitest Frontend & Cross-Platform UI Suite** | Shared frontend (on Windows x64) | `npm run test -- --run` | **PASS** (`12/12` files, **`53/53` tests passed**) |
| **Production Frontend Bundle** | Shared frontend (on Windows x64) | `npm run build` | **PASS** (`2,228` modules built cleanly) |
| **Rust Formatting** | All Rust sources (including Unix files) | `cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check` | **PASS** (`0` diffs) |
| **Rust Clippy (`-D warnings`, MSRV `1.77.2`)** | Windows target (`x86_64-pc-windows-msvc`) | `cargo clippy --offline --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings` | **PASS** (`0` warnings, `0` errors) |
| **Rust Unit, Policy, Diff & Windows Integration Suite** | Windows target (`x86_64-pc-windows-msvc`) | `cargo test --offline --manifest-path src-tauri/Cargo.toml` | **PASS** (**`94/94` lib tests passed**, `0` failed, `1` Phase 08 benchmark ignored; `unix_native_smoke` gated `#![cfg(unix)]`) |
| **Public Source Export Privacy & Standalone Compile Audit** | Extracted `v1.3.0-rc2-fix4` allowlist (on Windows x64) | Allowlist identifier/credential/history scan + `cargo check --all-targets --offline` | **PASS** (`0` host/personal/credential/private-report hits across `224` files; extracted archive compiles all targets) |

---

## 5. Staged Local Artifacts & Preserved Releases

*(All prior `dist-release/v1.3.0-rc2-fix3/`, `dist-release/v1.3.0-rc2-fix2/`, `dist-release/v1.3.0-rc2-fix1/`, `dist-release/v1.3.0-rc2/`, `dist-release/v1.3.0/`, `dist-release/v1.2.1-rc3/`, `v1.2.1-rc2/`, `v1.2.1/`, `v1.2.0-orbit`, `v1.1.0`, and `v1.0.0` artifacts remain intact and unmodified.)*

| Artifact | Path | Size | SHA-256 | Status |
| --- | --- | ---: | --- | --- |
| **Sanitized Allowlisted Source Export (`v1.3.0-rc2-fix4`)** | `dist-release/v1.3.0-rc2-fix4/GRAVITY-Orbit-v1.3.0-rc2-fix4-public-source.zip` | Recorded in `dist-release/v1.3.0-rc2-fix4/artifact-manifest.json` | Recorded in `.sha256` & `artifact-manifest.json` | **Privacy-audited (`0` hits) & standalone `cargo check --all-targets` verified** — ready for Codex CI push to `ci/v1.3.0-rc2-native` |
| **Windows x64 NSIS Installer (`UNSIGNED`, local `v1.3.0-rc2`)** | `dist-release/v1.3.0-rc2/GRAVITY_1.3.0_windows_x64-setup-UNSIGNED.exe` | `6,024,851` bytes (`5.75 MiB`) | `58fc64c0c6bce2983c7b0c5bf1bf1bf1668b131e2f0e17946e051268773b5770` | **Verified natively on Windows x64** (plus GitHub Actions run `49658205226` artifact [`16937070517`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49658205226/artifacts/16937070517)) |
| **Windows x64 Portable Archive (`UNSIGNED`, local `v1.3.0-rc2`)** | `dist-release/v1.3.0-rc2/GRAVITY_1.3.0_windows_x64-UNSIGNED.zip` | `8,061,909` bytes (`7.69 MiB`) | `c949abb454fe12c4b9ca4b839055096b566af844e8d3daed55b9a64fe37a976c` | **Verified natively on Windows x64** |
| **Linux `.deb` / `.rpm` & macOS `arm64` / `x64` `.dmg`** | Not yet produced | N/A | N/A | **Pending next CI run on `ci/v1.3.0-rc2-native` with `v1.3.0-rc2-fix4`** |

---

## 6. Historical Run 1 (`49635800271`, commit `71d3f04` — Predates `fix1`)

GitHub Actions run [`49635800271`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49635800271) on `ci/v1.3.0-rc2-native` (commit `71d3f046b721ba93f660d563bc64ffffa3674a45`):
- **Windows x64** ([`152868982321`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49635800271/job/152868982321)): `completed / success`.
- **Ubuntu 24.04** ([`152868981733`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49635800271/job/152868981733)), **Fedora 44** ([`152868982578`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49635800271/job/152868982578)), **macOS 15 arm64** ([`152868982439`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49635800271/job/152868982439)), and **macOS 15 Intel** ([`152868982396`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49635800271/job/152868982396)): failed at Unix Rust compile/Clippy (`AppError::drive_query` arg type, borrowed tray `Image<'_>`, `MockDriveProvider` import, `DirNode.top_files`, unused platform imports/Linux `unused_mut`). All resolved in `fix1` (local `d99c50c` / GitHub `f3446b9`).

---

## 7. Second Native CI Run (`49640496540`, commit `f3446b9`) Results & `v1.3.0-rc2-fix2` Corrections

Baseline GitHub Actions run [`49640496540`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49640496540) on [`ci/v1.3.0-rc2-native`](https://github.com/Akar-09/GRAVITY-Orbit/tree/ci/v1.3.0-rc2-native) at commit [`f3446b9`](https://github.com/Akar-09/GRAVITY-Orbit/commit/f3446b9bd667bd7318ca87595007a42d9b8b49d5):

| Job | Runner | Final Status | Recorded Result |
| --- | --- | --- | --- |
| **Windows x64** ([`152885777631`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49640496540/job/152885777631)) | `windows-latest` | **PASS (`success`)** | Passed `53/53` frontend tests, `93/93` Rust tests (`1` benchmark ignored), NSIS + portable build, isolated shutdown check, and uploaded unsigned Windows artifact [`16927722209`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49640496540/artifacts/16927722209). |
| **Linux Ubuntu 24.04 `.deb`** ([`152885776890`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49640496540/job/152885776890)) | `ubuntu-24.04` | **FAIL (`failure`, exit 101)** | Passed `53/53` frontend tests and compiled cleanly (no prior compile errors recurred); stopped at 2 Clippy lints before Rust tests and `.deb` packaging. No `.deb` produced. |
| **Linux Fedora 44 `.rpm`** ([`152885777680`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49640496540/job/152885777680)) | `fedora:44` container | **FAIL (`failure`, exit 101)** | Passed `53/53` frontend tests and compiled cleanly; stopped at the same 2 Clippy lints before Rust tests and `.rpm` packaging. No `.rpm` produced. |
| **macOS 15 Apple Silicon** ([`152885777655`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49640496540/job/152885777655)) | `macos-15` (`arm64`) | **FAIL (`failure`, exit 101)** | Passed `53/53` frontend tests and compiled cleanly; stopped at the same 2 Clippy lints before Rust tests and `.dmg` packaging. No `arm64` `.dmg` produced. |
| **macOS 15 Intel** ([`152885777603`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49640496540/job/152885777603)) | `macos-15-intel` (`x86_64`) | **FAIL (`failure`, exit 101)** | Passed `53/53` frontend tests and compiled cleanly; stopped at the same 2 Clippy lints before Rust tests and `.dmg` packaging. No `x64` `.dmg` produced. |

### Targeted Corrections Applied in `v1.3.0-rc2-fix2`

1. **MSRV `1.77.2` Compatibility (`src-tauri/src/platform/unix_cleanup_fs.rs:141–149`)**: Replaced `Option::is_none_or` (requires Rust `1.82.0`) with an explicit `match best.as_ref()` preserving longest-mount matching and equal-length tie-breaking. Audited the entire `src-tauri/` tree and confirmed zero remaining `.is_none_or(` calls.
2. **Optional Personal Folders (`src-tauri/src/platform/unix_safety_env.rs:145–158`)**: Replaced `for dir_opt in [...] { if let Some(d) = dir_opt { ... } }` with `.into_iter().flatten()` to satisfy `clippy::manual_flatten` while preserving XDG ordering, fallback behavior, and all three safety guards (`d != *home`, `d != Path::new("/")`, `!approved_personal_dirs.contains(&d)`).
3. **Fedora 44 Container `overlay` Root Handling (`src-tauri/tests/unix_native_smoke.rs:43–128`)**: Reads `/proc/self/mountinfo` via `parse_linux_mountinfo` + `is_eligible_local_linux_mount` so real Linux root mounts (e.g., Ubuntu 24.04 `ext4`) positively assert `/` discovery and capacity, while containerized virtual roots (`overlay` in `fedora:44`) positively verify exclusion of the virtual `/` mount rather than exposing virtual filesystems to users. Full real scan, cancellation, SQLite persistence/restart diff, and fail-closed cleanup refusal remain enforced on every Linux and macOS host.
4. **CI Reinstall Launch-Readiness & Package-Name Hardening (`.github/workflows/ci-build.yml`)**: Fixed a reinstall smoke-test race across Ubuntu, Fedora, and macOS where `grep -q "GRAVITY backend initialization complete"` could immediately match the preserved log entry from the initial install before the reinstalled process bound its Unix socket; each launch now counts prior readiness lines (`prev_ready_count`) and waits for a strictly higher count (`cur_ready_count > prev_ready_count`), and resolves Debian/RPM package names and macOS `CFBundleExecutable` dynamically from package metadata.

---

## 8. Third Native CI Run (`49645779329`, commit `7f112df`) Results & `v1.3.0-rc2-fix3` Correction

GitHub Actions run [`49645779329`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49645779329) on [`ci/v1.3.0-rc2-native`](https://github.com/Akar-09/GRAVITY-Orbit/tree/ci/v1.3.0-rc2-native) at commit `7f112df` (Fix 2):

| Job | Runner | Final Status | Recorded Result |
| --- | --- | --- | --- |
| **Windows x64** | `windows-latest` | **PASS (`success`)** | Passed `53/53` frontend tests, `93/93` Rust tests (`1` explicit performance benchmark ignored), NSIS + portable build, and uploaded unsigned Windows artifact [`16931155915`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49645779329/artifacts/16931155915). |
| **Linux Ubuntu 24.04 `.deb`** ([`152904721956`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49645779329/job/152904721956)) | `ubuntu-24.04` | **FAIL (`failure`)** | Passed `53/53` frontend tests and cleared both Fix 1 Clippy errors; stopped only on `-D unused-imports` for `use std::fs;` at `src-tauri/tests/perf_bench.rs:2`. No `.deb` produced. |
| **Linux Fedora 44 `.rpm`** ([`152904721530`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49645779329/job/152904721530)) | `fedora:44` container | **FAIL (`failure`)** | Passed `53/53` frontend tests and cleared both Fix 1 Clippy errors; stopped only on `-D unused-imports` at `src-tauri/tests/perf_bench.rs:2`. No `.rpm` produced. |
| **macOS 15 Apple Silicon** ([`152904722673`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49645779329/job/152904722673)) | `macos-15` (`arm64`) | **FAIL (`failure`)** | Passed `53/53` frontend tests and cleared both Fix 1 Clippy errors; stopped only on `-D unused-imports` at `src-tauri/tests/perf_bench.rs:2`. No `arm64` `.dmg` produced. |
| **macOS 15 Intel** ([`152904722253`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49645779329/job/152904722253)) | `macos-15-intel` (`x86_64`) | **FAIL (`failure`)** | Passed `53/53` frontend tests and cleared both Fix 1 Clippy errors; stopped only on `-D unused-imports` at `src-tauri/tests/perf_bench.rs:2`. No `x64` `.dmg` produced. |

### Targeted Correction Applied in `v1.3.0-rc2-fix3`

- **Integration-Test Import Gate (`src-tauri/tests/perf_bench.rs:2`)**: Added `#[cfg(windows)]` immediately above `use std::fs;` because `fs::create_dir_all` and `fs::write` are only invoked inside the `#[cfg(windows)]` NTFS benchmark block (lines 189–258). Audited every remaining import in `tests/perf_bench.rs` and confirmed all others are used by the cross-platform synthetic benchmark. Preserves MSRV `1.77.2`, strict `cargo clippy --all-targets -- -D warnings`, both integration test targets (`tests/perf_bench.rs` and `tests/unix_native_smoke.rs`), Fedora `overlay` filtering, CI reinstall readiness checks, Windows system-file protections, and fail-closed read-only Linux/macOS cleanup mode.

---

## 9. Fourth Native CI Run (`49658205226`, commit `8c294e4`) Results & `v1.3.0-rc2-fix4` Corrections

GitHub Actions run [`49658205226`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49658205226) on [`ci/v1.3.0-rc2-native`](https://github.com/Akar-09/GRAVITY-Orbit/tree/ci/v1.3.0-rc2-native) at commit `8c294e4` (Fix 3):

| Job | Runner | Final Status | Recorded Result |
| --- | --- | --- | --- |
| **Windows x64** | `windows-latest` | **PASS (`success`)** | Passed `53/53` frontend tests, `93/93` Rust tests (`1` benchmark ignored), NSIS + portable build, and uploaded unsigned Windows artifact [`16937070517`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49658205226/artifacts/16937070517). |
| **Linux Ubuntu 24.04 `.deb`** ([`152949319390`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49658205226/job/152949319390)) | `ubuntu-24.04` | **FAIL (`failure`)** | Passed `53/53` frontend tests, Clippy (`0` warnings), and `60` Rust library tests; failed 4 Windows-path library assertions before `unix_native_smoke` and `.deb` packaging. No `.deb` produced. |
| **Linux Fedora 44 `.rpm`** ([`152949319311`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49658205226/job/152949319311)) | `fedora:44` container | **FAIL (`failure`)** | Passed `53/53` frontend tests, Clippy (`0` warnings), and `60` Rust library tests; failed the same 4 Windows-path assertions before `unix_native_smoke` and `.rpm` packaging. No `.rpm` produced. |
| **macOS 15 Apple Silicon** ([`152949319719`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49658205226/job/152949319719)) | `macos-15` (`arm64`) | **FAIL (`failure`)** | Passed `53/53` frontend tests, Clippy (`0` warnings), and `59` Rust library tests; failed the same 4 Windows-path assertions before `unix_native_smoke` and `.dmg` packaging. No `arm64` `.dmg` produced. |
| **macOS 15 Intel** ([`152949319201`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49658205226/job/152949319201)) | `macos-15-intel` (`x86_64`) | **FAIL (`failure`)** | Passed `53/53` frontend tests, Clippy (`0` warnings), and `59` Rust library tests; failed the same 4 Windows-path assertions before `unix_native_smoke` and `.dmg` packaging. No `x64` `.dmg` produced. |

### Targeted Corrections Applied in `v1.3.0-rc2-fix4`

1. **Hygiene Test OS Binding (`src-tauri/src/cleanup/safety_policy.rs`)**: Updated `rejects_dangerous_aliases_ads_traversal_and_device_paths` to test all Windows positive and negative fixtures via `validate_raw_path_hygiene_for_os(raw, HostOsFamily::Windows)` while keeping the production wrapper `validate_raw_path_hygiene` bound to `HostOsFamily::current()`.
2. **Explicit Windows Context in Largest-Files Test (`src-tauri/src/scanner/tree_index.rs`)**: Gave the `D:\` fixture in `queries_largest_files_across_nested_directories_with_category_filter` an explicit Windows `SafetyEnvironmentSnapshot` (`os_family: HostOsFamily::Windows`) and invoked `query_largest_files_with_policy` for all queries (keeping all ranking, filtering, and count assertions intact).
3. **OS-Aware Structural Leaf/Parent Parsing (`src-tauri/src/cleanup/safety_policy.rs`)**: Added `split_structural_parent_and_leaf_for_os` in `classify_scanned_tree_path` so Windows contexts split parent and leaf using validated Windows separators (preserving `X:\` drive roots) on every host OS—resolving both `protects_paging_os_boot_registry_installed_apps_games_other_profiles_and_gravity_across_volumes` and `v121_followup_largest_files_separates_protected_temporary_personal_and_unverified_groups`—while Linux/macOS preserve native POSIX `Path::parent()` / `Path::file_name()` semantics (including literal backslashes and filename case) and all live canonicalization and mutation gates remain unchanged. Added unit test `splits_structural_windows_paths_cross_platform_while_preserving_posix_semantics`.
4. **Explicit Integration Smoke Step (`.github/workflows/ci-build.yml`)**: Added explicit `cargo test --manifest-path src-tauri/Cargo.toml --test unix_native_smoke -- --nocapture` (with `--target` on macOS) right after `cargo test` in Ubuntu, Fedora, and macOS jobs to verify actual volume discovery, scan, snapshot persistence, diff, and fail-closed cleanup refusal before packaging.

---

## 10. macOS Unsigned Testing Notice & Release Recommendation

- **macOS Signing / Notarization**: Unsigned macOS `.dmg` packages produced by CI without Apple Developer credentials are strictly for **controlled testing**, not untrusted public distribution. Never instruct users to disable Gatekeeper or SIP. Public macOS distribution requires Apple **Developer ID Application** code signing and notarization (`codesign --verify --deep --strict` and `spctl -a -t exec -vv GRAVITY.app`) as a separate release step.
- **Recommendation**: Hand off `dist-release/v1.3.0-rc2-fix4/GRAVITY-Orbit-v1.3.0-rc2-fix4-public-source.zip` to Codex to fast-forward [`ci/v1.3.0-rc2-native`](https://github.com/Akar-09/GRAVITY-Orbit/tree/ci/v1.3.0-rc2-native) and trigger the next native CI run. Verify actual package creation, installation, launch, clean shutdown, and reinstall across Ubuntu `amd64` `.deb`, Fedora `x86_64` `.rpm`, macOS Apple Silicon `.dmg`, and macOS Intel `.dmg` before approving any public release update.
