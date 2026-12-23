# GRAVITY v1.4.0 (`rc1` Direct Drive Management & Cross-Platform Orbit), v1.3.0, v1.2.1, v1.2.0, v1.1.0 & v1.0.0 — Release Notes

**Product**: GRAVITY — Intelligent Storage Detective (*"Every gigabyte has a story."*)  
**Latest Candidate**: `v1.4.0-rc1` (Windows Direct Drive Management with verified safety hardening + Cross-Platform Orbit CI pipelines for Windows `x64` NSIS upgrade, Ubuntu 24.04 `.deb`, Fedora 44 `.rpm`, macOS 15 `arm64` `.dmg`, and macOS 15 Intel `x64` `.dmg`)  
**Preserved Previous Releases**: Public `v1.3.0`, `v1.3.0-rc2`, `1.2.1-rc3`, `1.2.1-rc2`, `1.2.1`, `1.2.0-orbit`, `1.1.0`, and `1.0.0`  
**Signing & Publishing Status**: **`UNSIGNED`** *(explicitly labeled unsigned candidate builds; code signing, Apple notarization, and GitHub release publishing remain paused pending 5-platform CI verification and owner approval)*

---

## Staged Local Deliverables & Integrity Checksums

| Release | Artifact | Path | Size | SHA-256 | Native Verification Status |
| --- | --- | --- | ---: | --- | --- |
| **`v1.4.0-rc1`** *(Current Candidate)* | **Windows x64 Per-User NSIS Installer (`UNSIGNED`)** | `dist-release/v1.4.0-rc1/GRAVITY_1.4.0_windows_x64-setup-UNSIGNED.exe` | `6,184,286` bytes (`5.90 MiB`) | `5e2d3a5471bba30c6a7eddb355b61c0e8f6cb42f95e5b5d4ea56cec30a6ae9c4` | Local gates & isolated `f1455e6` E2E **PASS**; standard `v1.3.0 -> v1.4.0` CI upgrade pending hosted `windows-latest` run |
| **`v1.4.0-rc1`** | **Windows x64 Portable Binary Archive (`UNSIGNED`)** | `dist-release/v1.4.0-rc1/GRAVITY_1.4.0_windows_x64-UNSIGNED.zip` | `8,298,671` bytes (`7.91 MiB`) | `6efa28d3e4294fba60b89de06b3087facc46d7e9a249415fecddeb869cc9e9b2` | Path-remapped binary privacy scan **CLEAN** (`0` hits) |
| **`v1.4.0-rc1`** | **Sanitized Allowlisted Public Source Archive** | `dist-release/v1.4.0-rc1/GRAVITY-Orbit-v1.4.0-rc1-public-source.zip` | See `artifact-manifest.json` | Recorded in `.sha256` & `artifact-manifest.json` | Privacy-audited (`0` hits) & clean-extract `cargo check --all-targets` verified |
| **`v1.4.0-rc1`** *(Pending Hosted CI)* | **Linux Ubuntu 24.04 (`amd64` `.deb`)** | `GRAVITY_1.4.0_linux_amd64-UNSIGNED.deb` | Pending `ubuntu-24.04` CI run | Pending CI | Ready for hosted `linux-deb-x64` CI run |
| **`v1.4.0-rc1`** *(Pending Hosted CI)* | **Linux Fedora 44 (`x86_64` `.rpm`)** | `GRAVITY_1.4.0_linux_x86_64-UNSIGNED.rpm` | Pending `fedora:44` CI run | Pending CI | Ready for hosted `linux-rpm-x64` CI run |
| **`v1.4.0-rc1`** *(Pending Hosted CI)* | **macOS 15 Apple Silicon (`arm64` `.dmg`) & Intel (`x64` `.dmg`)** | `GRAVITY_1.4.0_macos_{arm64,x64}-UNSIGNED.dmg` | Pending `macos-15` & `macos-15-intel` CI runs | Pending CI | Ready for hosted `macos` matrix CI runs (unsigned/un-notarized testing candidates) |
| **`v1.3.0-rc2`** *(Preserved)* | **Windows x64 Per-User NSIS Installer (`UNSIGNED`)** | `dist-release/v1.3.0-rc2/GRAVITY_1.3.0_windows_x64-setup-UNSIGNED.exe` | `6,024,851` bytes (`5.75 MiB`) | `58fc64c0c6bce2983c7b0c5bf1bf1bf1668b131e2f0e17946e051268773b5770` | Preserved prior candidate |
| **`v1.3.0` (`rc1`)** *(Preserved)* | **Windows x64 Per-User NSIS Installer (`UNSIGNED`)** | `dist-release/v1.3.0/GRAVITY_1.3.0_windows_x64-setup-UNSIGNED.exe` | `6,017,175` bytes (`5.74 MiB`) | `0974d23cad989e6db5c2199a7ec5f553535d03221febccc234443bda84912af0` | Preserved prior candidate |
| **`v1.2.1-rc3`** *(Preserved Windows Hotfix)* | **Per-User NSIS Installer (`UNSIGNED`)** | `dist-release/v1.2.1-rc3/GRAVITY_1.2.1_x64-setup-UNSIGNED.exe` | `5,958,558` bytes (`5.68 MiB`) | `7c5655c31abb1dc3cbb8847c9bc9d4a6e6ce55f8a24b2b2a4322c05a7f6ece8c` | Preserved Windows safety hotfix |
| **`v1.2.1-rc2`** *(Preserved)* | **Per-User NSIS Installer (`UNSIGNED`)** | `dist-release/v1.2.1-rc2/GRAVITY_1.2.1_x64-setup-UNSIGNED.exe` | `5,948,311` bytes (`5.67 MiB`) | `e44b8ce437bf7b295488aff507f761da0c1489ff3e854886fd56dc0d30883e90` | Preserved |
| **`v1.2.1`** *(Preserved `rc1`)* | **Per-User NSIS Installer (`UNSIGNED`)** | `dist-release/v1.2.1/GRAVITY_1.2.1_x64-setup-UNSIGNED.exe` | `5,903,824` bytes (`5.63 MiB`) | `88d0c90785340f963a4349157e1b42f56880841b4fe591ff53b203792b9f4` | Preserved |
| **`v1.2.0-orbit`** *(Preserved)* | **Per-User NSIS Installer (`UNSIGNED`)** | `dist-release/GRAVITY_1.2.0-orbit_x64-setup-UNSIGNED.exe` | `5,853,924` bytes (`5.58 MiB`) | `1677e528a8bd327fd2d8b1af5846c564cbb39a72095e8b2cf48c8e6876245dea` | Preserved |
| **`v1.1.0`** *(Preserved)* | **Per-User NSIS Installer (`UNSIGNED`)** | `dist-release/GRAVITY_1.1.0_x64-setup-UNSIGNED.exe` | `5,266,768` bytes (`5.02 MiB`) | `62920addf92b2feac4cfeeb1ebe7fb4b9024acaee036a00fee89aa608a19cc0a` | Preserved |
| **`v1.0.0`** *(Preserved)* | **Per-User NSIS Installer (`UNSIGNED`)** | `dist-release/GRAVITY_1.0.0_x64-setup-UNSIGNED.exe` | `5,179,422` bytes (`4.94 MiB`) | `579666a5057e0a4e92bb96a4aa8f8b07f66941315f60bb2acb06d3f2094786b0` | Preserved |

> [!WARNING]
> **Unsigned Build Notice**: Candidate installers have **not** been Authenticode-signed or Apple-notarized because signing and public publishing remain paused pending 5-platform CI verification and owner approval. Verify the SHA-256 hash before running:
> ```powershell
> Get-FileHash -Algorithm SHA256 .\dist-release\v1.4.0-rc1\GRAVITY_1.4.0_windows_x64-setup-UNSIGNED.exe
> ```
> Expected `Hash`: `5E2D3A5471BBA30C6A7EDDB355B61C0E8F6CB42F95E5B5D4EA56CEC30A6AE9C4`

---

## Highlights in `v1.4.0-rc1`

1. **Windows Direct Drive Management with Verified Safety Hardening (`f1455e6`)**:
   - **Storage Explorer Removal (Windows):** Select verified eligible personal files, personal folders, or standalone portable app folders in the list or treemap. **Move to Recycle Bin** is the default (with 3-layer pre-flight policy/quota/`subst` checks, `FOF_WANTNUKEWARNING`, and `$Recycle.Bin` positive verification so silent permanent deletion can never occur), and **Delete permanently** stays a separate explicit choice using verified exclusive handles.
   - **Direct Installed App & Game Uninstall (Windows):** Replaces the legacy Windows Settings handoff with direct invocation of verified official `.exe` uninstallers, interactive MSI (`msiexec.exe /X {GUID}`), and Steam uninstall dialogs, followed by a fresh post-uninstall scan and exact **Free before / Free after / Free space change** reporting.
   - **Hardened System, Driver, Shared Runtime & Save Protection:** Blocks hardware/OEM drivers, ODBC/OLE DB/Npcap/USBPcap, directories with root `.sys` driver artifacts, shared runtimes, critical OS/OEM services, and `pnputil`/`dpinst`/`dism` wrappers from uninstall while keeping their install folders protected from raw file/folder deletion. Disables direct Xbox/Microsoft Store `PackageManager::RemovePackageAsync` removal to protect local saves and package AppData.
2. **Upgraded 5-Platform CI Release Verification (`.github/workflows/ci-build.yml`)**:
   - Adds automated standard-identity Windows `v1.3.0 -> v1.4.0` upgrade, synthetic DB history/snapshots/settings preservation, clean launch/shutdown, uninstall, and reinstall verification (`scripts/ci/verify-windows-standard-installer.ps1`) plus the native Windows integration test suite (`src-tauri/tests/windows_direct_mgmt_smoke.rs`).
   - Preserves read-only Linux (`ubuntu-24.04` `.deb`, `fedora:44` `.rpm`) and macOS (`macos-15` Apple Silicon `.dmg`, `macos-15-intel` Intel `.dmg`) storage inspection, Changes, and fail-closed refusal of destructive actions (`src-tauri/tests/unix_native_smoke.rs`), with explicit `codesign` and `spctl` signing/notarization reporting. See [`docs/RELEASE_VERIFICATION_REPORT_v1.4.0.md`](RELEASE_VERIFICATION_REPORT_v1.4.0.md) and [`docs/DIRECT_DRIVE_MANAGEMENT_REPORT.md`](DIRECT_DRIVE_MANAGEMENT_REPORT.md).
