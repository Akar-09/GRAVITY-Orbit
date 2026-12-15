# GRAVITY — Intelligent Storage Detective

> **Every gigabyte has a story.**

GRAVITY Orbit is a local-first native desktop application for **Windows 10/11 (`x64`)**, **Linux (`amd64` / `x86_64`)**, and **macOS (`Apple Silicon arm64` & `Intel x64`)** built with **Tauri v2**, **Rust**, **React 19**, **Strict TypeScript**, and **SQLite**. It helps you recognize your drives and volumes immediately, explore where disk space went, compare dated storage changes over time, and inspect temporary files safely—with zero accounts, zero telemetry, and strict fail-closed file safety.

**Current Release**: `v1.3.0` — **GRAVITY Orbit (Cross-Platform Windows, Linux & macOS)**

---

## Platform Support & Installer Matrix (`v1.3.0-rc2`)

| Operating System | Architecture | Package Format | Artifact Naming Convention | Destructive File Actions | Native Verification Status |
| --- | --- | --- | --- | --- | --- |
| **Windows 10 / 11** | `x86_64` | Per-user NSIS `.exe` + Portable `.zip` | `GRAVITY_1.3.0_windows_x64-setup-UNSIGNED.exe` | **Enabled** (Win32 exclusive-handle verified delete & same-drive Quarantine) | **Verified natively** on Windows x64 (`93/93` Rust + `53/53` Vitest + isolated binary launch/shutdown check) |
| **Linux (Ubuntu 24.04 LTS baseline)** | `amd64` (`x86_64`) | Debian `.deb` (`WebKitGTK 4.1`) | `GRAVITY_1.3.0_linux_amd64-UNSIGNED.deb` | **Read-only fail-closed** (**Show in File Manager** + read-only temp inspection) | **Pending native CI build & launch verification** on `ubuntu-24.04` in [`.github/workflows/ci-build.yml`](.github/workflows/ci-build.yml) (not yet tested on native Linux hardware/CI) |
| **Linux (Fedora 44 baseline)** | `x86_64` | Native Fedora `.rpm` (`WebKitGTK 4.1`) | `GRAVITY_1.3.0_linux_x86_64-UNSIGNED.rpm` | **Read-only fail-closed** (**Show in File Manager** + read-only temp inspection) | **Pending native CI build & launch verification** inside `fedora:44` in [`.github/workflows/ci-build.yml`](.github/workflows/ci-build.yml) (not yet tested on native Fedora) |
| **macOS 15 (Apple Silicon baseline)** | `arm64` (`aarch64`) | Drag-to-Applications `.dmg` (`GRAVITY.app`) | `GRAVITY_1.3.0_macos_arm64-UNSIGNED.dmg` | **Read-only fail-closed** (**Reveal in Finder** + read-only temp inspection) | **Pending native CI build & launch verification** on `macos-15` in [`.github/workflows/ci-build.yml`](.github/workflows/ci-build.yml) (not yet tested on native macOS; older macOS versions are not claimed without native test evidence) |
| **macOS 15 (Intel baseline)** | `x86_64` | Drag-to-Applications `.dmg` (`GRAVITY.app`) | `GRAVITY_1.3.0_macos_x64-UNSIGNED.dmg` | **Read-only fail-closed** (**Reveal in Finder** + read-only temp inspection) | **Pending native CI build & launch verification** on `macos-15-intel` in [`.github/workflows/ci-build.yml`](.github/workflows/ci-build.yml) (not yet tested on native Intel macOS; older macOS versions are not claimed without native test evidence) |

> [!NOTE]
> **Truthful Compatibility Policy**: GRAVITY only claims native OS/distro compatibility for platforms that have completed actual native package installation, launch, and regression verification. Linux `.deb`/`.rpm` and macOS `.dmg` builds are staged for native GitHub Actions runners (`ubuntu-24.04`, `fedora:44`, `macos-15`, `macos-15-intel`) and must pass native verification before public release links are published.

---

## Cross-Platform File Safety Guarantees (`v1.3.0`)

GRAVITY is **read-only by default** and never deletes or moves files automatically. Every scan classification, live inspection, temporary-file check, manual deletion, and Quarantine operation is governed by one central Rust safety policy (`src-tauri/src/cleanup/safety_policy.rs`) paired with an explicit `PlatformCapabilities` gate (`src-tauri/src/domain/platform.rs`):

- **Four-State Fail-Closed Classification (`RecognizedTemporaryFile`, `OrdinaryEligibleUserFile`, `Protected`, `UnknownOrUnverified`)**:
  - **Windows**: Protects Windows OS/System32/SysWOW64/WinSxS/servicing/drivers, Boot/EFI/Recovery, `pagefile.sys`/`hiberfil.sys`/`swapfile.sys` on any volume, system volume metadata, registry hives & crypto/credential stores, `Program Files*`/`ProgramData`/`WindowsApps`/AppData packages, custom software & managed game installations (directing users to Xbox, Steam, Epic, GOG, EA, Ubisoft, Battle.net, Riot, or Windows Settings), other users' profiles, system/read-only/locked/multi-hardlink/reparse/cloud-placeholder files, and GRAVITY's own executable/data/vault. Manual deletion requires positive personal-location proof (`SHGetKnownFolderPath` or user-verified personal root), single-use atomic Rust session authorization, and exclusive-handle (`dwShareMode = 0`) identity verification. Same-drive Quarantine uses handle-bound `SetFileInformationByHandle(..., FileRenameInfo)` with three-outcome post-rename recovery reconciliation.
  - **Linux**: Protects `/boot`, `/efi`, `/etc`, `/usr`, `/bin`, `/sbin`, `/lib*`, `/var/lib`, `/var/cache`, `/opt`, `/snap`, `/proc`, `/sys`, `/dev`, `/run`, `/swapfile`, `lost+found`, Flatpak/Snap trees (`~/.var`, `~/snap`), user credentials/config (`~/.ssh`, `~/.gnupg`, `~/.config`, `~/.local/share`), other users' homes (`/root`, `/home/<other>`), privileged-UID files, immutable/append-only files, symlinks, multi-hardlinks, and GRAVITY's own binary/data. Preserves **case-sensitive** POSIX path identity across scanner, Explorer, safety checks, and SQLite (`Migration 10`).
  - **macOS**: Protects `/System`, `/Library`, `/Applications`, `/usr`, `/bin`, `/sbin`, `/private/{etc,var/db,var/vm}`, `sleepimage`/swapfiles, any `*.app` / `*.framework` / `*.kext` bundle anywhere on disk, `~/Library` (including `Keychains`, `Application Support`, `Caches`, `Containers`), Time Machine backups (`Backups.backupdb`, `*.backupbundle`), Spotlight/APFS metadata, `/Users/Shared` and `/Users/<other>`, `UF_IMMUTABLE | SF_IMMUTABLE` flags, `SF_DATALESS` cloud placeholders (0-byte non-hydrating accounting), symlinks, multi-hardlinks, and GRAVITY's own `.app`/data.
- **Truthful Fail-Closed Read-Only Destructive Mode on Linux & macOS**:
  - Because POSIX directory-entry `unlinkat`/`renameat` unlinks by `(dirfd, name)` rather than binding exclusively to an open file handle like Win32 `SetFileInformationByHandle` (`dwShareMode = 0`), Linux and macOS keep destructive in-app file deletion and Quarantine moves **disabled fail-closed** in both Rust (`CleanupCoordinator::ensure_destructive_supported`) and the Orbit UI (`supportsVerifiedManualDelete = false`, `supportsVerifiedCleanupDelete = false`, `supportsVerifiedQuarantine = false`).
  - On Linux and macOS, GRAVITY provides full read-only volume discovery, high-speed `O_NOFOLLOW` scanning, Orbit & treemap exploration, saved-snapshot diffing (**Changes**), background sudden-drop monitoring, read-only temporary-file inspection, and one-click **Show in File Manager** / **Reveal in Finder**.

See [`docs/CROSS_PLATFORM_PORT_REPORT.md`](docs/CROSS_PLATFORM_PORT_REPORT.md) and [`docs/FILE_DELETION_SAFETY_REPORT.md`](docs/FILE_DELETION_SAFETY_REPORT.md) for the complete architecture, compatibility matrix, and safety verification details.

---

## Core Capabilities Across Windows, Linux & macOS

- **GRAVITY Orbit Interface (Dark & Light Themes)**:
  - Slim full-width header (**My drive**, **Files**, **Cleanup**, **Changes**, **Settings**) with OS-native shortcuts (`Alt+1..5` & `Alt+Up` on Windows/Linux; `⌘1..5` & `⌘↑` plus native overlay traffic-light window controls on macOS).
  - Stable planet association by volume identity (`orbit-glacier.webp` for Windows `C:` and Unix `/` system volumes; `orbit-violet.webp` for secondary data volumes) with 3 keyboard-accessible largest-folder shortcuts and instant **Orbit ↔ Size map** switching.
- **Native Volume & Filesystem Discovery**:
  - **Windows**: `GetLogicalDrives` + `GetVolumeNameForVolumeMountPointW` (`vol:{...}`) + `GetDiskSpaceInformationW`.
  - **Linux**: `/proc/self/mountinfo` + `statvfs` + `/dev/disk/by-uuid` / `by-partuuid` stable IDs, skipping `/proc`/`/sys`/`/dev`/pseudo/network/snap-loop mounts and deduplicating bind mounts & Btrfs subvolumes (`btrfs-pool:*` shared-capacity notes).
  - **macOS**: `getfsstat` + `getattrlist(ATTR_VOL_UUID | ATTR_VOL_NAME)` + `pathconf(_PC_CASE_SENSITIVE)`, unifying APFS `/` (sealed System) and `/System/Volumes/Data` under one truthful user-facing `/` volume without double-counting shared APFS container free space (`apfs-container:diskX`).
- **Non-Following, Anchored, Non-Hydrating Directory Scanner**:
  - Multi-threaded cancellable walk (`FindFirstFileExW` on Windows; scan-root-anchored component-by-component `openat(O_NOFOLLOW | O_DIRECTORY | O_CLOEXEC)` + scan-start mount snapshot + `(st_dev, st_ino)` cycle guard + `fstatat(AT_SYMLINK_NOFOLLOW)` on Linux & macOS) using physical allocated blocks (`st_blocks * 512` on Unix; `GetCompressedFileSizeW` on Windows). Prevents concurrent ancestor symlink escape, skips same-device bind mounts and nested Btrfs subvolumes without per-directory mount re-reads, preserves per-volume case sensitivity (including case-sensitive APFS via `pathconf(_PC_CASE_SENSITIVE)`), and preserves collision-free non-UTF-8 Linux filenames.
- **Changes, Saved Scans, Tray Monitoring & Optional Consent-Gated AI Summaries**:
  - Local SQLite (`WAL` mode, schema `v10`) free-space history, compressed (`GRVTRZ`) saved-scan diffs, opt-in sudden-drop tray monitoring, Theil–Sen runway forecasting, and offline deterministic storage explanations with optional per-send path-free AI summaries (keys stored in Windows DPAPI, macOS Keychain, or Linux `libsecret` Secret Service).

---

## Build Prerequisites by Platform

Per the [Tauri v2 Prerequisites](https://v2.tauri.app/start/prerequisites/), install **Node.js 22 LTS**, **Rust stable (`>= 1.77.2`)**, and **Git**, plus your target OS dependencies:

- **Windows 10 / 11 (`x64`)**:
  - Visual Studio 2022 C++ Build Tools + Windows 10/11 SDK
  - Microsoft Edge WebView2 Runtime (pre-installed on Windows 10 1803+ and Windows 11)
- **Linux (Ubuntu 24.04 LTS `.deb` target)**:
  ```bash
  sudo apt-get update && sudo apt-get install -y \
    libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev \
    librsvg2-dev libssl-dev libxdo-dev build-essential patchelf \
    desktop-file-utils libsecret-tools xdg-utils xvfb xauth dbus dbus-x11
  ```
- **Linux (Fedora 44 `.rpm` native target)**:
  ```bash
  sudo dnf install -y webkit2gtk4.1-devel gtk3-devel libappindicator-gtk3-devel \
    librsvg2-devel openssl-devel libxdo-devel gcc gcc-c++ make pkgconf-pkg-config \
    patchelf rpm-build desktop-file-utils libsecret xdg-utils \
    xorg-x11-server-Xvfb xorg-x11-xauth dbus-daemon dbus-x11
  ```
- **macOS (`macos-15` Apple Silicon `arm64` & `macos-15-intel` Intel `x86_64`)**:
  - Xcode Command Line Tools (`xcode-select --install`)
  - Native architecture builds on matching Apple Silicon and Intel runners (`aarch64-apple-darwin` and `x86_64-apple-darwin`)

---

## Development, Testing & Native Packaging Commands

```bash
# Install frontend dependencies
npm ci

# Launch GRAVITY in native Tauri development mode
npm run tauri dev

# Frontend quality gates
npm run typecheck
npm run lint
npm run test -- --run
npm run build

# Rust formatting, lint & native backend test suite
cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml

# Platform-native installer builds (run on the matching OS/distro baseline)
npx tauri build --bundles nsis                                      # Windows x64 (.exe)
npx tauri build --bundles deb                                       # Linux Ubuntu 24.04 amd64 (.deb)
npx tauri build --bundles rpm                                       # Linux Fedora 44 x86_64 (.rpm)
npx tauri build --target aarch64-apple-darwin --bundles app,dmg     # macOS 15 Apple Silicon (.dmg)
npx tauri build --target x86_64-apple-darwin --bundles app,dmg      # macOS 15 Intel (.dmg)
```

---

## Repository Structure

```text
gravity/
├── .github/workflows/ci-build.yml      # Multi-OS Windows, Linux (.deb/.rpm) & macOS (.dmg) CI workflow
├── AGENTS.md                           # Engineering rules and cross-platform safety invariants
├── README.md                           # Product overview, platform matrix, safety guarantees & build guide
├── docs/
│   ├── PRODUCT_VISION.md               # Problem statement and product philosophy
│   ├── ARCHITECTURE.md                 # Shared Rust/React core and Windows/Linux/macOS platform adapters
│   ├── DESIGN_SYSTEM.md                # Orbit color tokens, WCAG contrast, typography, and motion rules
│   ├── RELEASE_NOTES.md                # Release deliverables, SHA-256 checksums, and platform notes
│   ├── CROSS_PLATFORM_PORT_REPORT.md   # v1.3.0 portability audit, OS capabilities, CI & verification report
│   └── FILE_DELETION_SAFETY_REPORT.md  # v1.2.1 (rc3) Windows file-deletion & Quarantine safety report
├── src/                                # Shared React 19 + Strict TypeScript + Zustand + ECharts Orbit UI
└── src-tauri/                          # Shared Rust core + cfg-gated Windows, Linux & macOS platform modules
```
