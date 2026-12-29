#!/usr/bin/env pwsh
# Exercise install, optional upgrade, repair, launch, and uninstall on a clean
# Windows 11 x64 acceptance VM. This intentionally refuses to modify a machine
# that already has Steward installed.

param(
    [Parameter(Mandatory = $true)]
    [string]$Msi,
    [string]$PreviousMsi = "",
    [string]$InstallDir = (Join-Path $env:ProgramFiles "Steward"),
    [string]$OutDir = (Join-Path $PSScriptRoot "..\target\acceptance")
)

$ErrorActionPreference = "Stop"
$Msi = (Resolve-Path -LiteralPath $Msi).Path
if ($PreviousMsi) {
    $PreviousMsi = (Resolve-Path -LiteralPath $PreviousMsi).Path
}

$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = [Security.Principal.WindowsPrincipal]::new($identity)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw "run this script from an elevated PowerShell session"
}
if (Test-Path -LiteralPath $InstallDir) {
    throw "$InstallDir already exists; run this script only on a clean acceptance VM"
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$runDir = Join-Path $OutDir ("msi-lifecycle-" + (Get-Date -Format "yyyyMMdd-HHmmss"))
New-Item -ItemType Directory -Force -Path $runDir | Out-Null
$dataDir = Join-Path $runDir "data"
New-Item -ItemType Directory -Force -Path $dataDir | Out-Null

$runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
$runValueName = "Steward"
$savedAutostart = [pscustomobject]@{
    Exists = $false
    Value = $null
}
try {
    $savedAutostart.Value = Get-ItemPropertyValue -LiteralPath $runKey -Name $runValueName
    $savedAutostart.Exists = $true
} catch {
    $savedAutostart.Exists = $false
}

$oldDataDir = $env:STEWARD_DATA_DIR
$env:STEWARD_DATA_DIR = $dataDir
$checks = [ordered]@{}
$failure = $null
$runningUpgradeProcess = $null
$executableEvidence = $null

function Invoke-Msi([string]$Package, [string]$Action, [string]$Name) {
    $log = Join-Path $runDir "$Name.log"
    $arguments = @($Action, "`"$Package`"", "/qn", "/norestart", "/l*v", "`"$log`"")
    $process = Start-Process -FilePath "msiexec.exe" -ArgumentList $arguments -Wait -PassThru
    if ($process.ExitCode -notin @(0, 3010)) {
        throw "msiexec $Action failed for $Package with exit code $($process.ExitCode); see $log"
    }
}

function Assert-Installed([string]$ExpectedVersion) {
    $exe = Join-Path $InstallDir "steward-app.exe"
    if (-not (Test-Path -LiteralPath $exe)) {
        throw "installed executable is missing: $exe"
    }
    $actual = (Get-Item -LiteralPath $exe).VersionInfo.ProductVersion
    if ($actual -ne $ExpectedVersion) {
        throw "installed product version is '$actual', expected '$ExpectedVersion'"
    }
    $stdout = Join-Path $runDir "summon-hotkey.txt"
    $stderr = "$stdout.err"
    $process = Start-Process -FilePath $exe -ArgumentList "--print-summon-hotkey" `
        -RedirectStandardOutput $stdout -RedirectStandardError $stderr -Wait -PassThru
    if ($process.ExitCode -ne 0 -or -not (Get-Content -Raw -LiteralPath $stdout).Trim()) {
        throw "installed executable failed its launch smoke check"
    }
    Write-Host "Steward $ExpectedVersion installed and launched successfully."
}

function Get-AutostartValue {
    $key = Get-Item -LiteralPath $runKey -ErrorAction SilentlyContinue
    if ($null -eq $key) {
        return $null
    }
    $value = $key.PSObject.Properties[$runValueName]
    if ($null -eq $value) {
        return $null
    }
    return $value.Value
}

function Assert-Autostart([string]$ExpectedValue) {
    $actual = Get-AutostartValue
    if ($null -eq $actual -or -not $actual.Equals($ExpectedValue, [StringComparison]::OrdinalIgnoreCase)) {
        throw "autostart value is '$actual', expected '$ExpectedValue'"
    }
}

try {
    if ($PreviousMsi) {
        Invoke-Msi $PreviousMsi "/i" "install-previous"
        $previousExe = Join-Path $InstallDir "steward-app.exe"
        $previousVersion = [string](Get-Item -LiteralPath $previousExe).VersionInfo.ProductVersion
        Assert-Installed $previousVersion
        $checks.previousInstallAndLaunch = "pass"

        # Exercise the running-app upgrade path and leave user state that the
        # new installer must preserve or synchronize.
        $preservedData = Join-Path $dataDir "upgrade-preserved.txt"
        Set-Content -Encoding ASCII -LiteralPath $preservedData -Value "preserve across upgrade"

        $runningUpgradeProcess = Start-Process -FilePath $previousExe -PassThru
        Start-Sleep -Milliseconds 750
        $runningUpgradeProcess.Refresh()
        if ($runningUpgradeProcess.HasExited) {
            throw "the previous installed executable exited before the upgrade"
        }
        $checks.runningUpgradePrecondition = "pass"

        # Set the stale value after startup repair has run so the new
        # installer, rather than the old executable, must synchronize it.
        $staleAutostart = '"C:\steward-acceptance-previous\steward-app.exe"'
        New-Item -Path $runKey -Force | Out-Null
        Set-ItemProperty -LiteralPath $runKey -Name $runValueName `
            -Value $staleAutostart -Type String

        Invoke-Msi $Msi "/i" "major-upgrade"
        if (-not $runningUpgradeProcess.WaitForExit(5000)) {
            throw "major upgrade did not close the running previous executable"
        }
        $checks.runningUpgradeClosedApplication = "pass"

        if (-not (Test-Path -LiteralPath $preservedData) -or
            (Get-Content -Raw -LiteralPath $preservedData).Trim() -ne "preserve across upgrade") {
            throw "major upgrade did not preserve user data in $dataDir"
        }
        $checks.userDataPreserved = "pass"

        $expectedAutostart = '"' + (Join-Path $InstallDir "steward-app.exe") + '"'
        Assert-Autostart $expectedAutostart
        $checks.autostartPreservedAndRepaired = "pass"
    } else {
        Invoke-Msi $Msi "/i" "clean-install"
        $checks.cleanInstall = "pass"
    }

    $installedExe = Join-Path $InstallDir "steward-app.exe"
    $version = [string](Get-Item -LiteralPath $installedExe).VersionInfo.ProductVersion
    Assert-Installed $version
    $checks.currentInstallAndLaunch = "pass"

    Remove-Item -LiteralPath $installedExe -Force
    Invoke-Msi $Msi "/famus" "repair"
    Assert-Installed $version
    $executableEvidence = [ordered]@{
        path = $installedExe
        version = $version
        sha256 = (Get-FileHash -LiteralPath $installedExe -Algorithm SHA256).Hash.ToLowerInvariant()
    }
    $checks.repair = "pass"

    Invoke-Msi $Msi "/x" "uninstall"
    if (Test-Path -LiteralPath $InstallDir) {
        throw "uninstall left the installation directory behind: $InstallDir"
    }
    if ($null -ne (Get-AutostartValue)) {
        throw "uninstall left the per-user autostart entry behind"
    }
    $checks.uninstall = "pass"
    Write-Host "MSI clean install, upgrade, repair, launch, and uninstall checks passed."
} catch {
    $failure = $_.Exception.Message
} finally {
    if ($null -ne $runningUpgradeProcess) {
        $runningUpgradeProcess.Refresh()
        if (-not $runningUpgradeProcess.HasExited) {
            Stop-Process -Id $runningUpgradeProcess.Id -Force -ErrorAction SilentlyContinue
            $runningUpgradeProcess.WaitForExit(5000) | Out-Null
        }
    }
    if ($savedAutostart.Exists) {
        Set-ItemProperty -LiteralPath $runKey -Name $runValueName `
            -Value $savedAutostart.Value -Type String
    } else {
        Remove-ItemProperty -LiteralPath $runKey -Name $runValueName `
            -ErrorAction SilentlyContinue
    }
    $env:STEWARD_DATA_DIR = $oldDataDir

    $windows = Get-ItemProperty -LiteralPath "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion"
    $summary = [ordered]@{
        executable = $executableEvidence
        msi = [ordered]@{
            path = $Msi
            sha256 = (Get-FileHash -LiteralPath $Msi -Algorithm SHA256).Hash.ToLowerInvariant()
        }
        previousMsi = if ($PreviousMsi) {
            [ordered]@{
                path = $PreviousMsi
                sha256 = (Get-FileHash -LiteralPath $PreviousMsi -Algorithm SHA256).Hash.ToLowerInvariant()
            }
        } else {
            $null
        }
        environment = [ordered]@{
            computerName = $env:COMPUTERNAME
            windowsProductName = [string]$windows.ProductName
            windowsDisplayVersion = [string]$windows.DisplayVersion
            windowsBuild = [string]$windows.CurrentBuild
            windowsUBR = [string]$windows.UBR
            architecture = $env:PROCESSOR_ARCHITECTURE
            userInteractive = [Environment]::UserInteractive
        }
        checks = $checks
        failure = $failure
        logs = @(
            Get-ChildItem -LiteralPath $runDir -Filter "*.log" -File |
                Select-Object -ExpandProperty FullName
        )
    }
    $summaryPath = Join-Path $runDir "summary.json"
    $summary | ConvertTo-Json -Depth 8 | Set-Content -Encoding UTF8 -LiteralPath $summaryPath
    Write-Host "MSI lifecycle evidence: $summaryPath"
}

if ($failure) {
    throw $failure
}
