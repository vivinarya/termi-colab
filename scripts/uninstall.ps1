[CmdletBinding()]
param(
    [switch]$PurgeConfig
)

$ErrorActionPreference = "Stop"

$InstallDir = Join-Path $env:LOCALAPPDATA "Programs\colab-tui"
$StartMenuShortcut = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\colab-tui.lnk"
$DesktopShortcut = Join-Path $env:USERPROFILE "Desktop\colab-tui.lnk"
$RegPath = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\colab-tui"
$ConfigDir = Join-Path $env:USERPROFILE ".config\colab-tui"
$WtFragmentDir = Join-Path $env:LOCALAPPDATA "Microsoft\Windows Terminal\Fragments\colab-tui"

foreach ($Shortcut in @($StartMenuShortcut, $DesktopShortcut)) {
    if (Test-Path $Shortcut) {
        Remove-Item -Force $Shortcut
    }
}

$UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
if ($UserPath) {
    $Filtered = $UserPath.Split(';') | Where-Object {
        (-not [string]::IsNullOrWhiteSpace($_)) -and ($_ -ne $InstallDir)
    }
    [Environment]::SetEnvironmentVariable("Path", ($Filtered -join ';'), "User")
}

if (Test-Path $RegPath) {
    Remove-Item -Path $RegPath -Recurse -Force
}

if (Test-Path $InstallDir) {
    Remove-Item -Path $InstallDir -Recurse -Force
}

if (Test-Path $WtFragmentDir) {
    Remove-Item -Path $WtFragmentDir -Recurse -Force
}

if ($PurgeConfig -and (Test-Path $ConfigDir)) {
    Remove-Item -Path $ConfigDir -Recurse -Force
}

Write-Host "[colab-tui] Uninstalled cleanly."
