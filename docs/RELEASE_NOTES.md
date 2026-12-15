# GRAVITY v1.3.0 (`rc2` Cross-Platform Orbit), v1.2.1 (`rc3`), v1.2.0, v1.1.0 & v1.0.0 — Release Notes

**Product**: GRAVITY — Intelligent Storage Detective (*"Every gigabyte has a story."*)  
**Latest Candidate**: `v1.3.0-rc2` (Cross-Platform Orbit for Windows `x64`, plus native CI pipelines for Ubuntu 24.04 `.deb`, Fedora 44 `.rpm`, macOS 15 `arm64` `.dmg`, and macOS 15 Intel `x64` `.dmg`)  
**Preserved Previous Releases**: `v1.3.0` (`rc1`), `1.2.1-rc3`, `1.2.1-rc2`, `1.2.1` (`rc1`), `1.2.0-orbit`, `1.1.0`, and `1.0.0` (`x86_64` Windows 10 / Windows 11)  
**Signing & Publishing Status**: **`UNSIGNED`** *(explicitly labeled unsigned candidate builds; signing and GitHub publishing remain paused pending owner approval)*

---

## Staged Local Deliverables & Integrity Checksums

| Release | Artifact | Path | Size | SHA-256 | Native Verification Status |
| --- | --- | --- | ---: | --- | --- |
| **`v1.3.0-rc2`** *(Current Candidate)* | **Windows x64 Per-User NSIS Installer (`UNSIGNED`)** | `dist-release/v1.3.0-rc2/GRAVITY_1.3.0_windows_x64-setup-UNSIGNED.exe` | `6,024,851` bytes (`5.75 MiB`) | `58fc64c0c6bce2983c7b0c5bf1bf1bf1668b131e2f0e17946e051268773b5770` | **Verified natively on Windows x64** |
| **`v1.3.0-rc2`** | **Windows x64 Portable Binary Archive (`UNSIGNED`)** | `dist-release/v1.3.0-rc2/GRAVITY_1.3.0_windows_x64-UNSIGNED.zip` | See `artifact-manifest.json` | Recorded in `.sha256` & `artifact-manifest.json` | **Verified natively on Windows x64** |
| **`v1.3.0-rc2`** | **Sanitized Allowlisted Public Source Archive** | `dist-release/v1.3.0-rc2/GRAVITY-Orbit-v1.3.0-rc2-public-source.zip` | See `artifact-manifest.json` | Recorded in `.sha256` & `artifact-manifest.json` | **Privacy-audited (`0` hits) & clean-extract build verified** |
| **`v1.3.0-rc2`** *(Pending Hosted CI)* | **Linux Ubuntu 24.04 (`amd64` `.deb`)** | `GRAVITY_1.3.0_linux_amd64-UNSIGNED.deb` | Pending `ubuntu-24.04` CI run | Pending CI | Awaiting owner authorization to run `.github/workflows/ci-build.yml` |
| **`v1.3.0-rc2`** *(Pending Hosted CI)* | **Linux Fedora 44 (`x86_64` `.rpm`)** | `GRAVITY_1.3.0_linux_x86_64-UNSIGNED.rpm` | Pending `fedora:44` CI run | Pending CI | Awaiting owner authorization to run `.github/workflows/ci-build.yml` |
| **`v1.3.0-rc2`** *(Pending Hosted CI)* | **macOS 15 Apple Silicon (`arm64` `.dmg`) & Intel (`x64` `.dmg`)** | `GRAVITY_1.3.0_macos_{arm64,x64}-UNSIGNED.dmg` | Pending `macos-15` & `macos-15-intel` CI runs | Pending CI | Awaiting owner authorization to run `.github/workflows/ci-build.yml` |
| **`v1.3.0` (`rc1`)** *(Preserved)* | **Windows x64 Per-User NSIS Installer (`UNSIGNED`)** | `dist-release/v1.3.0/GRAVITY_1.3.0_windows_x64-setup-UNSIGNED.exe` | `6,017,175` bytes (`5.74 MiB`) | `0974d23cad989e6db5c2199a7ec5f553535d03221febccc234443bda84912af0` | Preserved prior candidate |
| **`v1.2.1-rc3`** *(Preserved Windows Hotfix)* | **Per-User NSIS Installer (`UNSIGNED`)** | `dist-release/v1.2.1-rc3/GRAVITY_1.2.1_x64-setup-UNSIGNED.exe` | `5,958,558` bytes (`5.68 MiB`) | `7c5655c31abb1dc3cbb8847c9bc9d4a6e6ce55f8a24b2b2a4322c05a7f6ece8c` | Preserved Windows safety hotfix |
| **`v1.2.1-rc2`** *(Preserved)* | **Per-User NSIS Installer (`UNSIGNED`)** | `dist-release/v1.2.1-rc2/GRAVITY_1.2.1_x64-setup-UNSIGNED.exe` | `5,948,311` bytes (`5.67 MiB`) | `e44b8ce437bf7b295488aff507f761da0c1489ff3e854886fd56dc0d30883e90` | Preserved |
| **`v1.2.1`** *(Preserved `rc1`)* | **Per-User NSIS Installer (`UNSIGNED`)** | `dist-release/v1.2.1/GRAVITY_1.2.1_x64-setup-UNSIGNED.exe` | `5,903,824` bytes (`5.63 MiB`) | `88d0c90785340f963a4349157e1b42f56880841b4fe591ff53b203792b9f4` | Preserved |
| **`v1.2.0-orbit`** *(Preserved)* | **Per-User NSIS Installer (`UNSIGNED`)** | `dist-release/GRAVITY_1.2.0-orbit_x64-setup-UNSIGNED.exe` | `5,853,924` bytes (`5.58 MiB`) | `1677e528a8bd327fd2d8b1af5846c564cbb39a72095e8b2cf48c8e6876245dea` | Preserved |
| **`v1.1.0`** *(Preserved)* | **Per-User NSIS Installer (`UNSIGNED`)** | `dist-release/GRAVITY_1.1.0_x64-setup-UNSIGNED.exe` | `5,266,768` bytes (`5.02 MiB`) | `62920addf92b2feac4cfeeb1ebe7fb4b9024acaee036a00fee89aa608a19cc0a` | Preserved |
| **`v1.0.0`** *(Preserved)* | **Per-User NSIS Installer (`UNSIGNED`)** | `dist-release/GRAVITY_1.0.0_x64-setup-UNSIGNED.exe` | `5,179,422` bytes (`4.94 MiB`) | `579666a5057e0a4e92bb96a4aa8f8b07f66941315f60bb2acb06d3f2094786b0` | Preserved |

> [!WARNING]
> **Unsigned Build Notice**: Candidate installers have **not** been Authenticode-signed or Apple-notarized because signing and public publishing remain paused for owner review. Verify the SHA-256 hash before running:
> ```powershell
> Get-FileHash -Algorithm SHA256 .\dist-release\v1.3.0-rc2\GRAVITY_1.3.0_windows_x64-setup-UNSIGNED.exe
> ```
> Expected `Hash`: `58FC64C0C6BCE2983C7B0C5BF1BF1BF1668B131E2F0E17946E051268773B5770`

---

## Highlights in `v1.3.0-rc2`

1. **Updated Native CI Pipeline (`.github/workflows/ci-build.yml`)**:
   - Replaces retired `macos-14` with native `macos-15` (`arm64`) and `macos-15-intel` (`x86_64`), replaces EOL `fedora:41` with native `fedora:44` `.rpm` building and verification, migrates Ubuntu `.deb` builds to `ubuntu-24.04` with auto-detected dependencies, and adds real packaged application launch, clean `--shutdown-existing` exit, uninstall data-preservation, and reinstall checks across all Linux and macOS targets.
2. **Targeted Unix Filesystem & Native Safety Fixes**:
   - Adds scan-root-anchored component-by-component `openat(..., O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)` traversal in `unix_fs.rs`, scan-start mount snapshots catching same-device bind mounts and nested Btrfs subvolumes without per-directory mount re-reads, `(st_dev, st_ino)` cycle protection, per-volume case-sensitive APFS detection (`pathconf(_PC_CASE_SENSITIVE)` + `ATTR_VOL_NAME = 0x0000_2000` fix), collision-free non-UTF-8 Linux filename encoding with fail-closed action refusal, and the native Unix end-to-end smoke suite (`src-tauri/tests/unix_native_smoke.rs`).
3. **Preserved `v1.2.1-rc3` Windows Safety & Fail-Closed Read-Only Mode on Linux/macOS**:
   - Retains all `v1.2.1-rc3` Windows exclusive-handle deletion, Quarantine reconciliation, and atomic Rust confirmation revocation guarantees while keeping Linux and macOS strictly read-only fail-closed (`Show in File Manager` / `Reveal in Finder`). See [`docs/CROSS_PLATFORM_PORT_REPORT.md`](CROSS_PLATFORM_PORT_REPORT.md) for the full compatibility and verification matrix.
