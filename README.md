<div align="center">

<img src="assets/gravity.png" width="96" height="96" alt="GRAVITY icon" />

# GRAVITY Orbit

**Find out where your disk space went.**

[![Version 1.2.0](https://img.shields.io/badge/Orbit-v1.2.0-a897ff?style=for-the-badge)](https://github.com/mahamadmahsn763-commits/GRAVITY-Orbit/releases/tag/v1.2.0)
[![Windows 10 and 11 x64](https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-6685e5?style=for-the-badge)](https://github.com/mahamadmahsn763-commits/GRAVITY-Orbit/releases/download/v1.2.0/GRAVITY_1.2.0-orbit_x64-setup-UNSIGNED.exe)
![Light and dark modes](https://img.shields.io/badge/Themes-Light%20%2B%20Dark-37d6aa?style=for-the-badge)

### [↓ Download GRAVITY for Windows (.exe)](https://github.com/mahamadmahsn763-commits/GRAVITY-Orbit/releases/download/v1.2.0/GRAVITY_1.2.0-orbit_x64-setup-UNSIGNED.exe)

**5.58 MiB** · Unsigned installer · No account required

[Quick start](#quick-start) · [Release notes](https://github.com/mahamadmahsn763-commits/GRAVITY-Orbit/releases/tag/v1.2.0) · [SHA-256](https://github.com/mahamadmahsn763-commits/GRAVITY-Orbit/releases/download/v1.2.0/GRAVITY_1.2.0-orbit_x64-setup-UNSIGNED.exe.sha256)

</div>

GRAVITY shows which folders use the most space, what grew since your last scan, and which temporary files you can review for cleanup.

## Quick start

1. **Choose your drive.** Open the [Windows installer](https://github.com/mahamadmahsn763-commits/GRAVITY-Orbit/releases/download/v1.2.0/GRAVITY_1.2.0-orbit_x64-setup-UNSIGNED.exe) and follow the setup steps. In **My drive**, select a drive and click **Scan drive**. Scanning leaves your files in place.
2. **Find the biggest folders.** Click a folder beside the planet or switch to **Size map**. Open **Files** to sort by size or show an item in Windows Explorer.
3. **Track what grows.** Open **Changes** and save a starting scan. When free space drops, scan again and compare the two results.
4. **Review temporary files.** In **Cleanup**, scan for suggestions. Each item starts unchecked. Select only the files you recognize and check the full paths before confirming.

> **Permanent deletion cannot be undone.** If you're unsure, leave the file unchecked. A same-drive **Quarantine** keeps eligible files available to restore and usually leaves free space unchanged.

## Keyboard shortcuts

| My drive | Files | Cleanup | Changes | Settings | Cancel a scan |
| :---: | :---: | :---: | :---: | :---: | :---: |
| `Alt+1` | `Alt+2` | `Alt+3` | `Alt+4` | `Alt+5` | `Esc` |

## Installation notes

- **Windows 10 or 11, x64.** Setup may need internet access to install Microsoft Edge WebView2. Drive scans and saved comparisons work offline.
- **Unsigned build.** Windows may show an unknown publisher warning. Only run the installer if you trust its source.
- **Choose the `.exe`** on the [release page](https://github.com/mahamadmahsn763-commits/GRAVITY-Orbit/releases/tag/v1.2.0). GitHub's automatic ZIP and TAR archives contain the guide and icon.

<details>
<summary><strong>Verify the download with SHA-256</strong></summary>

Open PowerShell in the folder containing the installer and run

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath '.\GRAVITY_1.2.0-orbit_x64-setup-UNSIGNED.exe'
```

Compare the result with the [checksum file](https://github.com/mahamadmahsn763-commits/GRAVITY-Orbit/releases/download/v1.2.0/GRAVITY_1.2.0-orbit_x64-setup-UNSIGNED.exe.sha256). If they differ, do not run the installer.

```text
1677e528a8bd327fd2d8b1af5846c564cbb39a72095e8b2cf48c8e6876245dea
```

</details>
