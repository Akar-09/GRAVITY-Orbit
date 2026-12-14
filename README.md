<div align="center">

<img src="assets/gravity.png" width="96" height="96" alt="GRAVITY icon" />

# GRAVITY Orbit

**Find out where your disk space went.**

[![Version 1.2.0](https://img.shields.io/badge/Orbit-v1.2.0-a897ff?style=for-the-badge)](../../releases/latest)
[![Windows 10 and 11 x64](https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-6685e5?style=for-the-badge)](../../releases/latest)
[![Light and dark modes](https://img.shields.io/badge/Themes-Light%20%2B%20Dark-37d6aa?style=for-the-badge)](#screenshots)

### [↓ Download GRAVITY for Windows](../../releases/latest)

Unsigned Windows x64 installer · No account required

[Quick start](#quick-start) · [Screenshots](#screenshots) · [Release notes](../../releases/latest) · [SHA-256](../../releases/latest)

</div>

[![GRAVITY Orbit showing free space, the largest folders and temporary files on a test drive](assets/orbit.png)](assets/orbit.png)

## Quick start

1. **Choose your drive.** Download the `.exe` from [Releases](../../releases/latest) and follow the setup steps. In **My drive**, select a drive and click **Scan drive**. Scanning leaves your files in place.
2. **Find the biggest folders.** Click a folder beside the planet or switch to **Size map**. Open **Files** to sort by size or show an item in Windows Explorer.
3. **Track what grows.** Open **Changes** and save a starting scan. When free space drops, scan again and compare the two results.
4. **Review temporary files.** In **Cleanup**, scan for suggestions. Each item starts unchecked. Select only the files you recognize and check the full paths before confirming.

> **Permanent deletion cannot be undone.** If you're unsure, leave the file unchecked. A same-drive **Quarantine** keeps eligible files available to restore and usually leaves free space unchanged.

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

- **Windows 10 or 11, x64.** Setup may need internet access to install Microsoft Edge WebView2. Drive scans and saved comparisons work offline.
- **Unsigned build.** Windows may show an unknown publisher warning. Only run the installer if you trust its source.
- **Choose the `.exe`** on the [release page](../../releases/latest). GitHub's automatic ZIP and TAR archives contain the source code.

## Build from source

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

Each published installer should include a SHA-256 checksum on the [release page](../../releases/latest). Verify it with PowerShell before running an unsigned installer:

```powershell
Get-FileHash -Algorithm SHA256 -Path .\GRAVITY_1.2.0*
```

Compare the installer hash with its accompanying checksum.

