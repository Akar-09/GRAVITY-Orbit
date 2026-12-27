<div align="center">

<img src="assets/gravity.png" width="96" height="96" alt="GRAVITY icon" />

# GRAVITY Orbit

**Find out where your disk space went.**

[![GRAVITY Orbit v1.4.0](https://img.shields.io/badge/Orbit-v1.4.0-a897ff?style=for-the-badge)](https://github.com/Akar-09/GRAVITY-Orbit/releases/tag/v1.4.0)
[![Windows, macOS and Linux](https://img.shields.io/badge/Windows%20%C2%B7%20macOS%20%C2%B7%20Linux-6685e5?style=for-the-badge)](#download-gravity-orbit-v140)
[![Light and dark modes](https://img.shields.io/badge/Themes-Light%20%2B%20Dark-37d6aa?style=for-the-badge)](#screenshots)

</div>

## Download GRAVITY Orbit v1.4.0

| Your system | Download |
| --- | --- |
| **Windows 10 or 11** · 64-bit Intel or AMD | **[Windows installer (.exe)](https://github.com/Akar-09/GRAVITY-Orbit/releases/download/v1.4.0/GRAVITY_1.4.0_windows_x64-setup-UNSIGNED.exe)** or [Portable ZIP](https://github.com/Akar-09/GRAVITY-Orbit/releases/download/v1.4.0/GRAVITY_1.4.0_windows_x64-UNSIGNED.zip) |
| **Mac** · Apple silicon (M-series) | [Apple silicon (.dmg)](https://github.com/Akar-09/GRAVITY-Orbit/releases/download/v1.4.0/GRAVITY_1.4.0_macos_arm64-UNSIGNED.dmg) |
| **Mac** · Intel | [Intel Mac (.dmg)](https://github.com/Akar-09/GRAVITY-Orbit/releases/download/v1.4.0/GRAVITY_1.4.0_macos_x64-UNSIGNED.dmg) |
| **Ubuntu** · 64-bit Intel or AMD | [Ubuntu package (.deb)](https://github.com/Akar-09/GRAVITY-Orbit/releases/download/v1.4.0/GRAVITY_1.4.0_linux_amd64-UNSIGNED.deb) |
| **Fedora** · 64-bit Intel or AMD | [Fedora package (.rpm)](https://github.com/Akar-09/GRAVITY-Orbit/releases/download/v1.4.0/GRAVITY_1.4.0_linux_x86_64-UNSIGNED.rpm) |

**Which Mac do I have?** Open **Apple menu → About This Mac**. If you see **Chip** with an Apple M-series name, choose Apple silicon. If you see **Processor** with an Intel name, choose Intel Mac.

> [!WARNING]
> **Mac users** — Apple hasn’t notarized these builds. Gatekeeper may block GRAVITY on first launch. If you trust the download, try opening the app once, then look for **Open Anyway** in **System Settings → Privacy & Security**. [Apple’s guide](https://support.apple.com/en-us/102445)

Windows may show an unknown publisher warning. The Windows and Linux downloads are unsigned.

[Quick start](#quick-start) · [Screenshots](#screenshots) · [Release notes](https://github.com/Akar-09/GRAVITY-Orbit/releases/tag/v1.4.0) · [SHA-256 checksums](https://github.com/Akar-09/GRAVITY-Orbit/releases/download/v1.4.0/SHA256SUMS.txt)

[![GRAVITY Orbit showing free space, the largest folders and temporary files on a test drive](assets/orbit.png)](assets/orbit.png)

## Quick start

1. **Choose your drive.** Open GRAVITY. In **My drive**, select a drive and click **Scan drive**. Scanning leaves your files in place.
2. **Find the biggest folders.** Click a folder beside the planet or switch to **Size map**. Open **Files** to sort by size or show an item in your file manager.
3. **Track what grows.** Open **Changes** and save a starting scan. When free space drops, scan again and compare the two results.
4. **Review temporary files on Windows.** In **Cleanup**, scan for suggestions. Each item starts unchecked. Select only the files you recognize and check the full paths before confirming.

> On **Windows**, **Move to Recycle Bin** is the default for eligible personal files. Permanent deletion requires separate confirmation and cannot be undone. On **Linux and macOS**, cleanup is read-only.

## Screenshots

These screenshots show GRAVITY v1.2.0 on a test drive. Click any image for a closer look.

| My drive · Light theme | Files · Inspect a folder |
| :---: | :---: |
| [![My drive in light mode](assets/light.png)](assets/light.png) | [![Files with sizes and guidance for installed games](assets/files.png)](assets/files.png) |
| **Changes · Compare saved scans** | **Cleanup · Review and restore** |
| [![Folder growth between two scans](assets/changes.png)](assets/changes.png) | [![Temporary files, measured free space and the quarantine vault](assets/cleanup.png)](assets/cleanup.png) |

## Keyboard shortcuts

| My drive | Files | Cleanup | Changes | Settings | Cancel a scan |
| :---: | :---: | :---: | :---: | :---: | :---: |
| `Alt+1` | `Alt+2` | `Alt+3` | `Alt+4` | `Alt+5` | `Esc` |

## Installation notes

- **Windows** — Run the installer, or extract the portable ZIP and open `gravity.exe`. Setup may need internet access to install Microsoft Edge WebView2.
- **Mac** — Open the disk image, drag **GRAVITY** into **Applications**, then launch it from there.
- **Linux** — Open the downloaded package in your software installer. The builds were tested on Ubuntu 24.04 and Fedora 44.

GitHub’s automatic **Source code** archives are for developers. Use the [downloads above](#download-gravity-orbit-v140) to install the app.

## Build from source

For the v1.4.0 build, start with the [source at the v1.4.0 tag](https://github.com/Akar-09/GRAVITY-Orbit/tree/v1.4.0). The following steps cover Windows.

GRAVITY uses Tauri v2, Rust, React, TypeScript, Vite, Tailwind CSS, SQLite, ECharts, Lucide and Zustand.

**Prerequisites**: Windows x64, Node.js with npm, Rust (stable, MSVC target), Microsoft Visual Studio Build Tools with Desktop development with C++, and Microsoft Edge WebView2.

```powershell
npm ci
npm run tauri dev
```

To compile an unsigned Windows installer:

```powershell
npm run tauri build -- --bundles nsis
```

The generated installer is in `src-tauri/target/release/bundle/nsis/`.

### Tests

```powershell
npm run typecheck
npm run lint
npm run test -- --run
cargo test --manifest-path src-tauri/Cargo.toml
```

See [architecture](docs/ARCHITECTURE.md), [design system](docs/DESIGN_SYSTEM.md), and [product vision](docs/PRODUCT_VISION.md).

## Privacy

Drive scans and saved comparisons work locally. Optional AI summaries require explicit configuration and consent. The public project contains source code and screenshots of a test drive; real machine-specific reports and development logs are excluded.

## Download integrity

[Download SHA256SUMS.txt](https://github.com/Akar-09/GRAVITY-Orbit/releases/download/v1.4.0/SHA256SUMS.txt) and compare the hash for your exact filename with the result from your computer. For example, run this in PowerShell from the folder containing the Windows installer.

```powershell
Get-FileHash -Algorithm SHA256 -Path .\GRAVITY_1.4.0_windows_x64-setup-UNSIGNED.exe
```
