# GRAVITY Orbit `v1.3.0-rc2` — Cross-Platform Port & Native Build Status Report

**Product**: GRAVITY — Intelligent Storage Detective (*"Every gigabyte has a story."*)  
**Milestone Version**: `1.3.0` (Candidate `v1.3.0-rc2`, continuing from commit `c8912bd`)  
**Branch**: `feature/v1.3.0-cross-platform` (branched from the untouched Windows `v1.2.1-rc3` safety checkpoint `3a13015` on `hotfix/v1.2.1-file-deletion-safety`)  
**Target Public Repository (Staged for Owner Review Only)**: `https://github.com/Akar-09/GRAVITY-Orbit`  
**Signing & Publishing Status**: **`UNSIGNED`** *(explicitly labeled unsigned candidate builds; signing, tagging, and GitHub publishing remain paused pending owner authorization)*

---

## 1. Executive Summary & Current Gate Status

1. **All Local Code, CI Workflow & Unix Filesystem Correctness Fixes Completed**:
   - **Obsolete CI Runners Replaced (`.github/workflows/ci-build.yml`)**: Replaced retired `macos-14` (retired November 2, 2026) with supported native runners **`macos-15`** (`arm64` / `aarch64-apple-darwin`) and **`macos-15-intel`** (`x86_64` / `x86_64-apple-darwin`) executing native `cargo test` on both architectures with `uname -m` verification; replaced EOL `fedora:41` with native **`fedora:44`** container builds and `dnf` install/launch/remove/reinstall checks (eliminating Ubuntu-to-Fedora RPM dependency drift); updated Debian `.deb` runner from deprecated `ubuntu-22.04` to **`ubuntu-24.04`** and removed overriding `deb.depends` in `src-tauri/tauri.conf.json` so Tauri auto-generates exact Ubuntu 24.04 shared-library dependencies (including `libayatana-appindicator3-1`).
   - **Packaged App Launch Smoke Verification Added to CI**: Every Linux (`.deb` / `.rpm`) and macOS (`.dmg`) CI job now installs the actual built package, checks binary architecture (`file` / `lipo -archs`), checks shared-library resolution (`ldd` failing on `not found`) and desktop entries (`desktop-file-validate`), launches the real packaged app as a standard non-root user inside an isolated `GRAVITY_APP_DATA_DIR` (`xvfb-run` + `dbus-run-session` on Linux; native `GRAVITY.app` on macOS), waits for `startup.ready` (`GRAVITY backend initialization complete`) and `gravity.db`, signals clean exit via `--shutdown-existing`, verifies uninstall preserves user data, and verifies reinstall + relaunch.
   - **Targeted Unix Filesystem & Native Correctness Hardening (`v1.3.0-rc2`)**:
     - Replaced full-path `open(..., O_NOFOLLOW)` in `src-tauri/src/platform/unix_fs.rs` with scan-root-anchored component-by-component `openat(..., O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)` via `UnixScanSessionReader` (`FsEntryReader::begin_scan_session`), preventing concurrent ancestor symlink substitution escape while explicitly allowing verified macOS root APFS firmlinks.
     - Snapshotted descendant mount points once per scan at scan start (zero per-directory `list_volumes()` or `/proc/self/mountinfo` re-reads), catching same-device bind mounts and nested Btrfs subvolumes alongside `(st_dev, st_ino)` directory cycle protection.
     - Added per-volume `is_case_sensitive` (`VolumeInfo.isCaseSensitive`), querying Darwin XNU `pathconf(mount, 11)` (`_PC_CASE_SENSITIVE`) in `macos_drives.rs`, fixing `ATTR_VOL_NAME` (`0x0000_2000` instead of `ATTR_VOL_MOUNTPOINT = 0x0000_1000`), fixing `diff_engine.rs` POSIX case preservation and frontend `normalizeWinPathKey`, and adding collision-free hex encoding (`\u{E000}raw:`) for non-UTF-8 Linux filenames in `domain/platform.rs` + `scanner/worker.rs` with fail-closed safety rejection in `cleanup/safety_policy.rs` and `unix_cleanup_fs.rs`.
     - Fixed Unix compile/Clippy issues caught during pre-CI line-by-line audit (`unix_fs.rs` trait types, `unix_cleanup_fs.rs` `creation_time_100ns` + anchored `verify_no_reparse_ancestors`, `unix_ai_provider.rs` IPv6 `[::1]:port` bracket formatting, and `#[allow(clippy::unnecessary_cast)]` for 64-bit POSIX `stat`/`statvfs` fields).
     - Added native Unix integration smoke test (`src-tauri/tests/unix_native_smoke.rs`) and unit regressions for swapped ancestors, sparse files, same-device bind mounts/Btrfs subvolumes, case-sensitive APFS diffs, and non-UTF-8 names.
2. **Hosted Native Linux & macOS CI Builds — Awaiting Owner Destination Authorization**:
   - **Why Linux `.deb`/`.rpm` and macOS `.dmg` binaries are not yet in `dist-release/v1.3.0-rc2/`**: This Windows x64 workstation has **no WSL installed**, **no Docker**, **no `gh` CLI**, **no connected GitHub plugin**, and **no configured `git remote`**. Native Linux and macOS packages **cannot** be honestly built or launch-tested from Windows.
   - Per Section 2 of the release policy, uploading source to a hosted GitHub repository/branch requires explicit owner authorization specifying the exact destination repository/branch and visibility (using a clean working tree derived strictly from the sanitized allowlisted export `GRAVITY-Orbit-v1.3.0-rc2-public-source.zip`, never private local git history or unreviewed reports). Once authorized and run, the four native Linux/macOS CI jobs will produce and verify the real installers for staging into `dist-release/v1.3.0-rc2/`.

---

## 2. Architecture & Targeted `v1.3.0-rc2` Hardening Summary

| Area | `v1.3.0` (`c8912bd`) Baseline | `v1.3.0-rc2` Hardening & Corrections |
| --- | --- | --- |
| **CI Runners & Native Packaging (`.github/workflows/ci-build.yml`)** | Retired `macos-14`, EOL `fedora:41` test-only of Ubuntu RPM, deprecated `ubuntu-22.04`, DMG mount / package inspect only | Supported **`ubuntu-24.04`** (`.deb`), native **`fedora:44`** container build + test (`.rpm`), **`macos-15`** (`arm64`) & **`macos-15-intel`** (`x86_64`) native `cargo test` + `.dmg`, plus real packaged GUI launch, `gravity.db` + `startup.ready` log check, `--shutdown-existing` clean exit, uninstall data-preservation check, and reinstall relaunch |
| **Unix Directory Traversal (`unix_fs.rs`)** | Full-path `open(O_NOFOLLOW)` (only leaf protected) + per-directory `list_volumes()` boundary lookup | `UnixScanSessionReader` anchored `OwnedFd` at `mount_root` with component-by-component `openat(O_RDONLY \| O_DIRECTORY \| O_NOFOLLOW \| O_CLOEXEC)`, scan-start mount snapshot (`nested_mount_paths`, catching same-device bind mounts & nested Btrfs subvolumes in $O(1)$), and `(st_dev, st_ino)` cycle guard |
| **Case Sensitivity & Non-UTF-8 (`domain/platform.rs`, `macos_drives.rs`, `diff_engine.rs`, `manualDeleteStore.ts`)** | Fixed OS-wide macOS case folding; lossy `to_string_lossy()` (`\u{FFFD}`) could collapse distinct non-UTF-8 Linux names | Per-volume `is_case_sensitive` (`pathconf(mount, _PC_CASE_SENSITIVE)` on macOS; filesystem-aware on Linux), POSIX case-preserving snapshot diffs, `ATTR_VOL_NAME = 0x0000_2000` fix on macOS, and lossless collision-free hex encoding (`\u{E000}raw:`) for non-UTF-8 Linux names with fail-closed action refusal |
| **Unix Safety & Fail-Closed Destructive Gate (`safety_policy.rs`, `unix_cleanup_fs.rs`, `coordinator.rs`)** | `supports_verified_* = false` on Linux/macOS; `verify_no_reparse_ancestors` walked full paths | Preserves all `v1.2.1-rc3` Windows guarantees; upgrades `unix_cleanup_fs.rs::verify_no_reparse_ancestors` to anchored `openat(O_NOFOLLOW)`, rejects non-UTF-8 placeholder strings fail-closed, and keeps Linux/macOS destructive deletion and Quarantine disabled fail-closed |
| **Optional AI Key Storage (`unix_ai_provider.rs`)** | macOS `Security.framework` (`SecKeychainFindGenericPassword` / `SecKeychainAddGenericPassword` / `SecKeychainItemModifyAttributesAndData` / `SecKeychainItemDelete`); Linux `secret-tool` stdin | Fixed IPv6 `[::1]:port` loopback bracket formatting and retained zero-redirect transport + fail-closed unavailability when `secret-tool` / Secret Service is absent |

---

## 3. Truthful Compatibility & Verification Matrix

> [!IMPORTANT]
> **No Untested OS Claims**: GRAVITY `v1.3.0-rc2` does **not** claim macOS 11+ compatibility or untested Linux distributions. Only environments where actual native builds and tests have executed are marked verified.

| Target OS & Baseline | Arch | Artifact | Signing Status | Native Build Status | Native Test & Launch Status | Destructive Mode |
| --- | --- | --- | --- | --- | --- | --- |
| **Windows 10 / 11** | `x86_64` | `GRAVITY_1.3.0_windows_x64-setup-UNSIGNED.exe` & `GRAVITY_1.3.0_windows_x64-UNSIGNED.zip` | `UNSIGNED` | **Built natively (path-remapped)** | **Verified natively**: `93/93` Rust tests, `53/53` Vitest tests, `0` Clippy warnings, isolated `gravity.exe --shutdown-existing` exit `0`, `0` privacy hits | **Enabled** (`v1.2.1-rc3` exclusive-handle verified) |
| **Linux Ubuntu 24.04 LTS** | `amd64` (`x86_64`) | `GRAVITY_1.3.0_linux_amd64-UNSIGNED.deb` | `UNSIGNED` | **Blocked locally** (awaiting hosted `ubuntu-24.04` CI run) | **Not yet executed natively** (portable parser/policy/UI tests verified locally; native `unix_fs` & `unix_native_smoke` + `apt`/Xvfb launch queued in CI) | **Read-only fail-closed** |
| **Linux Fedora 44** | `x86_64` | `GRAVITY_1.3.0_linux_x86_64-UNSIGNED.rpm` | `UNSIGNED` | **Blocked locally** (awaiting hosted `fedora:44` CI run) | **Not yet executed natively** (native `fedora:44` compile, `cargo test`, `dnf` install, non-root Xvfb launch, remove & reinstall queued in CI) | **Read-only fail-closed** |
| **macOS 15 (Apple Silicon)** | `arm64` | `GRAVITY_1.3.0_macos_arm64-UNSIGNED.dmg` | `UNSIGNED` *(testing candidate only)* | **Blocked locally** (awaiting hosted `macos-15` CI run) | **Not yet executed natively** (native `arm64` `cargo test`, `lipo`, `codesign -dv`, DMG install, native launch, remove & reinstall queued in CI) | **Read-only fail-closed** |
| **macOS 15 (Intel)** | `x86_64` | `GRAVITY_1.3.0_macos_x64-UNSIGNED.dmg` | `UNSIGNED` *(testing candidate only)* | **Blocked locally** (awaiting hosted `macos-15-intel` CI run) | **Not yet executed natively** (native `x86_64` `cargo test`, `lipo`, `codesign -dv`, DMG install, native launch, remove & reinstall queued in CI) | **Read-only fail-closed** |

---

## 4. Quality Gates Executed Locally (`PASS` on Windows x64)

| Gate | Command | Result |
| --- | --- | --- |
| **TypeScript Strict Check** | `npm run typecheck` | **PASS** (`0` errors) |
| **ESLint Check** | `npm run lint` | **PASS** (`0` errors, `0` warnings) |
| **Vitest Frontend & Cross-Platform UI Suite** | `npm run test -- --run` | **PASS** (`12/12` files, **`53/53` tests passed**, including new per-volume case-sensitive APFS test) |
| **Production Frontend Bundle** | `npm run build` | **PASS** (`2,228` modules built cleanly into `./dist`) |
| **Rust Formatting** | `cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check` | **PASS** (`0` diffs) |
| **Rust Clippy (`-D warnings`)** | `cargo clippy --offline --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings` | **PASS** (`0` warnings, `0` errors) |
| **Rust Unit, Policy, Diff & Windows Integration Suite** | `cargo test --offline --manifest-path src-tauri/Cargo.toml` | **PASS** (**`93/93` lib tests passed**, `0` failed, `1` explicit Phase 08 benchmark ignored; `unix_native_smoke` gated `#![cfg(unix)]` for Linux/macOS runners) |
| **Native Windows `v1.3.0-rc2` Release & NSIS Build** | `tauri build --bundles nsis -- --offline` (with `CARGO_ENCODED_RUSTFLAGS` path remapping) | **PASS** (`6,024,851` bytes, `0` host-path leaks) |
| **Isolated Binary Entrypoint Smoke** | `GRAVITY_APP_DATA_DIR=<temp> gravity.exe --shutdown-existing` | **PASS** (exit `0`) |
| **Public Source Export Allowlist, Privacy & Clean Compile Audit** | Extracted allowlist identifier scan + standalone `cargo check --offline` | **PASS** (`0` personal host paths, usernames, computer names, SIDs, or test accounts; clean extract compiles) |

---

## 5. Staged `dist-release/v1.3.0-rc2/` Artifacts & Checksums

*(All prior `dist-release/v1.3.0/`, `dist-release/v1.2.1-rc3/`, `v1.2.1-rc2/`, `v1.2.1/`, `v1.2.0-orbit`, `v1.1.0`, and `v1.0.0` files remain untouched.)*

| Artifact | Path | Size | SHA-256 | Native Verification Status |
| --- | --- | ---: | --- | --- |
| **Windows x64 NSIS Installer (`UNSIGNED`)** | `dist-release/v1.3.0-rc2/GRAVITY_1.3.0_windows_x64-setup-UNSIGNED.exe` | `6,024,851` bytes (`5.75 MiB`) | `58fc64c0c6bce2983c7b0c5bf1bf1bf1668b131e2f0e17946e051268773b5770` | **Verified natively on Windows x64** |
| **Windows x64 Portable Archive (`UNSIGNED`)** | `dist-release/v1.3.0-rc2/GRAVITY_1.3.0_windows_x64-UNSIGNED.zip` | Recorded in `artifact-manifest.json` | Recorded in `.sha256` & `artifact-manifest.json` | **Verified natively on Windows x64** |
| **Sanitized Public Source Export (`v1.3.0-rc2`)** | `dist-release/v1.3.0-rc2/GRAVITY-Orbit-v1.3.0-rc2-public-source.zip` | Recorded in `artifact-manifest.json` | Recorded in `.sha256` & `artifact-manifest.json` | **Privacy-audited (`0` hits) & clean-extract build verified** |
| **Linux `.deb` / `.rpm` & macOS `arm64` / `x64` `.dmg`** | Pending hosted CI download into `dist-release/v1.3.0-rc2/` | Pending CI | Pending CI | **Blocked pending owner authorization for hosted CI destination** |

---

## 6. First Native CI Run (`49635800271`) Findings & Targeted Fixes (`v1.3.0-rc2-fix1`)

GitHub Actions run [`49635800271`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49635800271) on approved build branch `ci/v1.3.0-rc2-native` (commit `71d3f046b721ba93f660d563bc64ffffa3674a45`) produced the following final job statuses:

| Job | Runner | Final Status | Recorded Result |
| --- | --- | --- | --- |
| **Windows x64** ([`152868982321`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49635800271/job/152868982321)) | `windows-latest` | **PASS (`success`)** | Passed frontend gates, Rust fmt/Clippy/tests, path-remapped NSIS + portable build, isolated `--shutdown-existing` smoke check, and uploaded `gravity-1.3.0-windows-x64-unsigned` (`11,010,389` bytes). |
| **Linux Ubuntu 24.04 `.deb`** ([`152868981733`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49635800271/job/152868981733)) | `ubuntu-24.04` | **FAIL (`failure`)** | Passed OS/arch check, WebKitGTK 4.1 deps, `53/53` Vitest, and `cargo fmt`; failed during `cargo clippy --all-targets -- -D warnings`. No `.deb` produced yet. |
| **Linux Fedora 44 `.rpm`** ([`152868982578`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49635800271/job/152868982578)) | `fedora:44` container | **FAIL (`failure`)** | Passed OS/arch check, Fedora 44 `dnf` deps, `53/53` Vitest, and `cargo fmt`; failed during `cargo clippy --all-targets -- -D warnings`. No `.rpm` produced yet. |
| **macOS 15 Apple Silicon** ([`152868982439`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49635800271/job/152868982439)) | `macos-15` (`arm64`) | **FAIL (`failure`)** | Passed `uname -m` (`arm64`), `53/53` Vitest, and `cargo fmt`; failed during `cargo clippy --all-targets -- -D warnings`. No `.dmg` produced yet. |
| **macOS 15 Intel** ([`152868982396`](https://github.com/Akar-09/GRAVITY-Orbit/actions/runs/49635800271/job/152868982396)) | `macos-15-intel` (`x86_64`) | **FAIL (`failure`)** | Passed `uname -m` (`x86_64`), `53/53` Vitest, and `cargo fmt`; failed during `cargo clippy --all-targets -- -D warnings`. No `.dmg` produced yet. |

Targeted fixes applied in `v1.3.0-rc2-fix1` (while keeping Clippy `-D warnings`, native Unix tests, and fail-closed read-only Linux/macOS capabilities intact):
1. **`linux_drives.rs:582` & `macos_drives.rs:476,489`**: Converted OS `std::io::Error` into `Some(err.to_string())` (`Option<String>`) for `AppError::drive_query`.
2. **`unix_tray.rs:73–76, 119–128`**: Replaced `.default_window_icon().cloned()` with an owned `Image<'static>` preserving exact RGBA dimensions (`Image::new_owned(img.rgba().to_vec(), img.width(), img.height())`) and converted the click guard to a `match` expression.
3. **`unix_cleanup_fs.rs:33, 270–295, 755`**: Fixed mock import to `crate::platform::provider::mock::MockDriveProvider`, gated `encode_posix_file_uri` with `#[cfg(not(target_os = "macos"))]`, and disambiguated `ENOTDIR` symlinks via `fstatat(AT_SYMLINK_NOFOLLOW)` for BSD/Darwin parity.
4. **`unix_fs.rs:170–178, 282–299, 450–468, 892, 1128`**: Fixed `DirNode.direct_files` in the Linux non-UTF-8 test, platform-split `is_strict_descendant_posix_bytes`/`normalize_mount_bytes_for_boundary` (`macos`), split `compute_allowed_devs_for_root` so Linux has zero `unused_mut`, gated `HostOsFamily` in `native_unix_tests` (`linux`), and added `ENOTDIR`-symlink disambiguation.
5. **`scanner/worker.rs:827–835`**: Gated Windows-only test imports (`ExplorerListingRequest`, `ExplorerSortField`, `SortDirection`, `fs`, `Command`) with `#[cfg(windows)]`.
6. **`cleanup/coordinator.rs` & `tests/unix_native_smoke.rs` (proactive second-round catches)**: Aligned `cleanup/coordinator.rs` Windows-only test hooks/helpers (`BeforeRegisterPreviewHook`, `before_register_preview_hook`, `set_env_path_overrides_for_test`, `set_before_register_preview_hook_for_test`) with `#[cfg(all(test, windows))]` so Unix Clippy reports zero dead code, and replaced `MockDriveProvider` in `tests/unix_native_smoke.rs` with a local `StaticVolumeProvider` so the integration test compiles cleanly against non-`#[cfg(test)]` `gravity_lib`.

---

## 7. macOS Unsigned Testing Notice & Release Recommendation

- **macOS Signing / Notarization**: Unsigned macOS `.dmg` candidates produced by CI without Apple Developer credentials are strictly for **controlled testing**, not untrusted public distribution. Never instruct end users to disable Gatekeeper or SIP. Public macOS distribution requires Apple **Developer ID Application** code signing (`APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`) and Apple notarization (`APPLE_API_ISSUER`, `APPLE_API_KEY`, `APPLE_API_KEY_PATH` or `APPLE_ID`/`APPLE_PASSWORD`/`APPLE_TEAM_ID`), verified with `codesign --verify --deep --strict` and `spctl -a -t exec -vv GRAVITY.app`.
- **Recommendation**: **Re-run `.github/workflows/ci-build.yml`** on the approved build branch `ci/v1.3.0-rc2-native` using the freshly audited `dist-release/v1.3.0-rc2-fix1/GRAVITY-Orbit-v1.3.0-rc2-fix1-public-source.zip` snapshot. Keep public release publishing on hold until all four native Linux/macOS jobs (`ubuntu-24.04`, `fedora:44`, `macos-15`, `macos-15-intel`) succeed and produce hash-verified `.deb`, `.rpm`, and `.dmg` installers.
