param(
    [Parameter(Mandatory = $true)]
    [string]$NewInstallerPath,
    [Parameter(Mandatory = $true)]
    [string]$ExpectedReleaseExePath,
    [Parameter(Mandatory = $true)]
    [string]$BaselineV130Url,
    [string]$BaselineV130Sha256 = "f7f2fa8dbeb283af4bd5d376566fe0bd6c2a689abf4824ce9360d44bc2738cc1",
    [string]$ExpectedVersion = "1.4.0"
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

# Safety guard: this script installs/uninstalls standard GRAVITY into the normal %LOCALAPPDATA%\GRAVITY
# slot and MUST only run inside a disposable CI runner (GITHUB_ACTIONS=true) or explicit opt-in VM.
if ($env:GITHUB_ACTIONS -ne "true" -and $env:GRAVITY_ALLOW_DISPOSABLE_STANDARD_INSTALLER_TEST -ne "1") {
    throw "Refusing to run standard-identity installer test outside a disposable CI runner or opt-in VM."
}

$installDir = Join-Path $env:LOCALAPPDATA "GRAVITY"
$installedExe = Join-Path $installDir "gravity.exe"
$uninstallerExe = Join-Path $installDir "uninstall.exe"
$appDataDir = Join-Path $env:LOCALAPPDATA "com.gravity.storagedetective"
$dbPath = Join-Path $appDataDir "gravity.db"
$logDir = Join-Path $appDataDir "logs"
$uninstRegPath = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\GRAVITY"
$seedScript = Join-Path $PSScriptRoot "seed_and_verify_upgrade_db.py"

if (-not (Test-Path -LiteralPath $NewInstallerPath)) {
    throw "New installer missing: $NewInstallerPath"
}
if (-not (Test-Path -LiteralPath $ExpectedReleaseExePath)) {
    throw "Expected release binary missing: $ExpectedReleaseExePath"
}
if (-not (Test-Path -LiteralPath $seedScript)) {
    throw "DB seed/verify script missing: $seedScript"
}

# Tauri's NSIS bundler changes its three-byte bundle marker from UNK to NSS.
# Verify everything else in the installed executable exactly.
function Get-ExpectedNsisExeHash {
    param([string]$ReleaseExePath)
    $bytes = [IO.File]::ReadAllBytes($ReleaseExePath)
    $marker = '__TAURI_BUNDLE_TYPE_VAR_UNK'
    $text = [Text.Encoding]::ASCII.GetString($bytes)
    $offset = $text.IndexOf($marker, [StringComparison]::Ordinal)
    if ($offset -ge 0) {
        if ($text.IndexOf($marker, $offset + $marker.Length, [StringComparison]::Ordinal) -ge 0) {
            throw 'More than one unpatched Tauri bundle marker; refusing ambiguous expected hash.'
        }
        $suffix = $offset + $marker.Length - 3
        $bytes[$suffix] = [byte][char]'N'
        $bytes[$suffix + 1] = [byte][char]'S'
        $bytes[$suffix + 2] = [byte][char]'S'
    }
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return ([BitConverter]::ToString($sha.ComputeHash($bytes))).Replace('-', '').ToLowerInvariant() }
    finally { $sha.Dispose() }
}

function Get-ReadyCount {
    if (-not (Test-Path -LiteralPath $logDir)) { return 0 }
    $count = 0
    Get-ChildItem -LiteralPath $logDir -Filter "*.log" -ErrorAction SilentlyContinue | ForEach-Object {
        $matches = Select-String -LiteralPath $_.FullName -SimpleMatch "GRAVITY backend initialization complete" -ErrorAction SilentlyContinue
        if ($matches) { $count += @($matches).Count }
    }
    return $count
}

function Invoke-LaunchAndCleanShutdown {
    param(
        [string]$Phase,
        [string]$ExpectedVersionTag,
        [switch]$LeaveRunning
    )
    Write-Host "=== Standard GRAVITY launch check ($Phase, expecting v$ExpectedVersionTag) ==="
    $prevReady = Get-ReadyCount
    $proc = Start-Process -FilePath $installedExe -WorkingDirectory $installDir -PassThru
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $ready = $false
    while ($sw.ElapsedMilliseconds -lt 30000) {
        $proc.Refresh()
        if ($proc.HasExited) {
            $logs = if (Test-Path -LiteralPath $logDir) { (Get-ChildItem -LiteralPath $logDir -Filter "*.log" | Get-Content -Tail 40) -join "`n" } else { "(no logs)" }
            throw "[$Phase] Standard gravity.exe exited prematurely with code $($proc.ExitCode). Logs:`n$logs"
        }
        if ((Test-Path -LiteralPath $dbPath) -and ((Get-ReadyCount) -gt $prevReady)) {
            $ready = $true
            break
        }
        Start-Sleep -Milliseconds 300
    }
    if (-not $ready) {
        try { $proc.Kill() } catch {}
        throw "[$Phase] Standard gravity.exe did not finish initialization within 30s."
    }

    $versionMatched = $false
    Get-ChildItem -LiteralPath $logDir -Filter "*.log" -ErrorAction SilentlyContinue | ForEach-Object {
        if (Select-String -LiteralPath $_.FullName -SimpleMatch "Initializing GRAVITY v$ExpectedVersionTag backend" -Quiet -ErrorAction SilentlyContinue) {
            $versionMatched = $true
        }
    }
    if (-not $versionMatched) {
        try { $proc.Kill() } catch {}
        throw "[$Phase] Expected startup log 'Initializing GRAVITY v$ExpectedVersionTag backend' not found."
    }

    if ($LeaveRunning) {
        Write-Host "LAUNCH_RUNNING[$Phase]=PASS (PID=$($proc.Id))"
        return $proc
    }

    $shutProc = Start-Process -FilePath $installedExe -ArgumentList "--shutdown-existing" -WorkingDirectory $installDir -Wait -PassThru
    if ($shutProc.ExitCode -ne 0) {
        try { $proc.Kill() } catch {}
        throw "[$Phase] --shutdown-existing returned exit code $($shutProc.ExitCode)."
    }
    if (-not $proc.WaitForExit(15000)) {
        try { $proc.Kill() } catch {}
        throw "[$Phase] Running standard gravity.exe did not exit cleanly after --shutdown-existing."
    }
    Write-Host "LAUNCH_AND_SHUTDOWN[$Phase]=PASS (exitCode=$($proc.ExitCode))"
    return $null
}

# 1. Clean baseline state in disposable CI runner
if (Test-Path -LiteralPath $uninstallerExe) {
    Start-Process -FilePath $uninstallerExe -ArgumentList "/S" -Wait | Out-Null
    Start-Sleep -Milliseconds 800
}
foreach ($p in @($installDir, $appDataDir)) {
    if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Recurse -Force }
}

# 2. Download & verify public v1.3.0 Windows installer (exact SHA-256 check)
$stageDir = Join-Path $env:TEMP "gravity-ci-std-installer-test"
New-Item -ItemType Directory -Force -Path $stageDir | Out-Null
$v130Installer = Join-Path $stageDir "GRAVITY_1.3.0_windows_x64-setup-UNSIGNED.exe"

Write-Host "Downloading public v1.3.0 baseline installer from $BaselineV130Url ..."
$downloaded = $false
for ($try = 1; $try -le 3; $try++) {
    try {
        Invoke-WebRequest -Uri $BaselineV130Url -OutFile $v130Installer -UseBasicParsing
        $downloaded = $true
        break
    } catch {
        Write-Host "Download attempt $try failed: $($_.Exception.Message)"
        Start-Sleep -Seconds 3
    }
}
if (-not $downloaded -or -not (Test-Path -LiteralPath $v130Installer)) {
    throw "Could not download public v1.3.0 baseline installer from $BaselineV130Url"
}

$actualV130Hash = (Get-FileHash -LiteralPath $v130Installer -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actualV130Hash -ne $BaselineV130Sha256.ToLowerInvariant()) {
    throw "Public v1.3.0 installer SHA-256 mismatch! Got $actualV130Hash, expected $BaselineV130Sha256"
}
Write-Host "PUBLIC_V130_BASELINE_DOWNLOAD=PASS (sha256=$actualV130Hash)"

# 3. Clean install of public v1.3.0 + launch + shutdown + seed synthetic history/snapshots/settings
$v130InstProc = Start-Process -FilePath $v130Installer -ArgumentList "/S" -Wait -PassThru
if ($v130InstProc.ExitCode -ne 0) { throw "Public v1.3.0 silent install failed: $($v130InstProc.ExitCode)" }
if (-not (Test-Path -LiteralPath $installedExe)) { throw "v1.3.0 gravity.exe missing after install" }
if (-not (Test-Path -Path $uninstRegPath)) { throw "v1.3.0 uninstall registry entry missing" }
$v130RegVer = (Get-ItemProperty -Path $uninstRegPath -ErrorAction SilentlyContinue).DisplayVersion
Write-Host "PUBLIC_V130_CLEAN_INSTALL=PASS (DisplayVersion=$v130RegVer)"

Invoke-LaunchAndCleanShutdown -Phase "v1.3.0-clean-install" -ExpectedVersionTag "1.3.0" | Out-Null

python $seedScript seed $dbPath
if ($LASTEXITCODE -ne 0) { throw "Seeding synthetic v1.3.0 history/snapshots/settings failed" }
python $seedScript verify $dbPath "pre-upgrade-v1.3.0"
if ($LASTEXITCODE -ne 0) { throw "Pre-upgrade DB verification failed" }

# 4. In-place upgrade from running v1.3.0 -> standard v1.4.0 NSIS installer (exercises hooks.nsh shutdown hook!)
$runningV130 = Invoke-LaunchAndCleanShutdown -Phase "v1.3.0-running-before-upgrade" -ExpectedVersionTag "1.3.0" -LeaveRunning
$upgradeProc = Start-Process -FilePath $NewInstallerPath -ArgumentList "/S" -Wait -PassThru
if ($upgradeProc.ExitCode -ne 0) { throw "Standard v$ExpectedVersion upgrade install failed: $($upgradeProc.ExitCode)" }
if (-not $runningV130.WaitForExit(15000)) {
    try { $runningV130.Kill() } catch {}
    throw "Running v1.3.0 process was not shut down cleanly by v$ExpectedVersion NSIS pre-install hook!"
}

$expectedExeHash = Get-ExpectedNsisExeHash -ReleaseExePath $ExpectedReleaseExePath
$upgradedExeHash = (Get-FileHash -LiteralPath $installedExe -Algorithm SHA256).Hash.ToLowerInvariant()
if ($upgradedExeHash -ne $expectedExeHash) {
    throw "Upgraded gravity.exe hash mismatch! Installed=$upgradedExeHash, Expected=$expectedExeHash"
}
$v140RegVer = (Get-ItemProperty -Path $uninstRegPath -ErrorAction SilentlyContinue).DisplayVersion
if ($v140RegVer -ne $ExpectedVersion) {
    throw "Expected upgraded DisplayVersion '$ExpectedVersion', got '$v140RegVer'"
}
Write-Host "STANDARD_UPGRADE_V130_TO_V140=PASS (DisplayVersion=$v140RegVer, ExeSha256=$upgradedExeHash)"

# 5. Launch upgraded standard v1.4.0, shut down cleanly, and verify synthetic history/snapshots/settings preserved!
Invoke-LaunchAndCleanShutdown -Phase "v$ExpectedVersion-post-upgrade" -ExpectedVersionTag $ExpectedVersion | Out-Null
python $seedScript verify $dbPath "post-upgrade-v$ExpectedVersion"
if ($LASTEXITCODE -ne 0) { throw "Post-upgrade DB preservation verification failed!" }

# 6. Full uninstall (must remove binary & registration while preserving user gravity.db) + clean reinstall!
if (-not (Test-Path -LiteralPath $uninstallerExe)) { throw "Uninstaller missing at $uninstallerExe" }
$uninstProc = Start-Process -FilePath $uninstallerExe -ArgumentList "/S" -Wait -PassThru
if ($uninstProc.ExitCode -ne 0) { throw "Uninstall failed with exit code $($uninstProc.ExitCode)" }
Start-Sleep -Milliseconds 1000
if (Test-Path -LiteralPath $installedExe) { throw "gravity.exe still present after uninstall!" }
if (Test-Path -Path $uninstRegPath) { throw "HKCU Uninstall\\GRAVITY registry key still present after uninstall!" }
if (-not (Test-Path -LiteralPath $dbPath)) { throw "User gravity.db was unexpectedly deleted during uninstall!" }
python $seedScript verify $dbPath "post-uninstall-preserved"
if ($LASTEXITCODE -ne 0) { throw "Post-uninstall DB preservation verification failed!" }
Write-Host "STANDARD_UNINSTALL_AND_DATA_PRESERVATION=PASS"

# Reinstall cleanly on top of preserved user data
$reinstProc = Start-Process -FilePath $NewInstallerPath -ArgumentList "/S" -Wait -PassThru
if ($reinstProc.ExitCode -ne 0) { throw "Reinstall failed with exit code $($reinstProc.ExitCode)" }
if (-not (Test-Path -LiteralPath $installedExe)) { throw "gravity.exe missing after reinstall!" }
if (-not (Test-Path -Path $uninstRegPath)) { throw "HKCU Uninstall\\GRAVITY key missing after reinstall!" }
Invoke-LaunchAndCleanShutdown -Phase "v$ExpectedVersion-post-reinstall" -ExpectedVersionTag $ExpectedVersion | Out-Null
python $seedScript verify $dbPath "post-reinstall-v$ExpectedVersion"
if ($LASTEXITCODE -ne 0) { throw "Post-reinstall DB verification failed!" }
Write-Host "STANDARD_REINSTALL_AND_LAUNCH=PASS"

# 7. Final cleanup of disposable CI runner
Start-Process -FilePath $uninstallerExe -ArgumentList "/S" -Wait | Out-Null
Start-Sleep -Milliseconds 800
foreach ($p in @($installDir, $appDataDir, $stageDir)) {
    if (Test-Path -LiteralPath $p) {
        Remove-Item -LiteralPath $p -Recurse -Force -ErrorAction SilentlyContinue
    }
}
if (Test-Path -LiteralPath $installedExe) { throw "Final cleanup left gravity.exe behind!" }
if (Test-Path -Path $uninstRegPath) { throw "Final cleanup left Uninstall\\GRAVITY registry key behind!" }
Write-Host "STANDARD_WINDOWS_INSTALLER_LIFECYCLE=ALL_PASS"
