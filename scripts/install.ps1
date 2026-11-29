[CmdletBinding()]
param(
    [string]$BinaryPath = ""
)

$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
$InstallDir = Join-Path $env:LOCALAPPDATA "Programs\colab-tui"
$TargetExe = Join-Path $InstallDir "colab-tui.exe"
$ConfigDir = Join-Path $env:USERPROFILE ".config\colab-tui"
$ExamplesDir = Join-Path $ConfigDir "examples"
$WorkspacesDir = Join-Path $ConfigDir "workspaces"

if ([string]::IsNullOrWhiteSpace($BinaryPath)) {
    Write-Host "[colab-tui] Building release binary..."
    Push-Location $RepoRoot
    try {
        cargo build --release --locked
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }
    } finally {
        Pop-Location
    }
    $BinaryPath = Join-Path $RepoRoot "target\release\colab-tui.exe"
}

if (-not (Test-Path $BinaryPath)) {
    throw "Release binary not found at '$BinaryPath'"
}

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
New-Item -ItemType Directory -Force -Path $ConfigDir | Out-Null
New-Item -ItemType Directory -Force -Path $ExamplesDir | Out-Null
New-Item -ItemType Directory -Force -Path $WorkspacesDir | Out-Null

Copy-Item -Force $BinaryPath $TargetExe
Copy-Item -Force (Join-Path $PSScriptRoot "uninstall.ps1") (Join-Path $InstallDir "uninstall.ps1")

$ExampleCfg = Join-Path $RepoRoot "colab-tui.example.toml"
$UserCfg = Join-Path $ConfigDir "config.toml"
if ((Test-Path $ExampleCfg) -and (-not (Test-Path $UserCfg))) {
    Copy-Item $ExampleCfg $UserCfg
}

$RepoExamples = Join-Path $RepoRoot "examples"
if (Test-Path $RepoExamples) {
    Copy-Item -Force (Join-Path $RepoExamples "*.toml") $ExamplesDir
}

# Add install dir to User PATH idempotently
$UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
$Segments = @()
if ($UserPath) {
    $Segments = $UserPath.Split(';') | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }
}
if ($Segments -notcontains $InstallDir) {
    $NewPath = ($Segments + $InstallDir) -join ';'
    [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
    Write-Host "[colab-tui] Added $InstallDir to User PATH."
}

# Install Windows Terminal JSON fragment for frosted-glass Acrylic transparency
$WtFragmentDir = Join-Path $env:LOCALAPPDATA "Microsoft\Windows Terminal\Fragments\colab-tui"
$WtFragmentPath = Join-Path $WtFragmentDir "termi-colab.json"
New-Item -ItemType Directory -Force -Path $WtFragmentDir | Out-Null
$WtFragment = @{
    '$schema' = "https://aka.ms/terminal-profiles-schema"
    profiles  = @(
        @{
            name              = "termi-colab"
            commandline       = "`"$TargetExe`" --in-place"
            startingDirectory = $env:USERPROFILE
            colorScheme       = "termi-colab Dusk"
            useAcrylic        = $true
            opacity           = 55
            padding           = "6"
            scrollbarState    = "hidden"
            tabTitle          = "termi-colab"
        }
    )
    schemes   = @(
        @{
            name                = "termi-colab Dusk"
            background          = "#0E101A"
            foreground          = "#C0CAF5"
            cursorColor         = "#F4978E"
            selectionBackground = "#2E3554"
            black               = "#15161E"
            red                 = "#F7768E"
            green               = "#73DACA"
            yellow              = "#F2C57C"
            blue                = "#1793D1"
            purple              = "#BB9AF7"
            cyan                = "#7DCFFF"
            white               = "#C0CAF5"
            brightBlack         = "#414868"
            brightRed           = "#F4978E"
            brightGreen         = "#9ECE6A"
            brightYellow        = "#F8AD9D"
            brightBlue          = "#7AA2F7"
            brightPurple        = "#C099FF"
            brightCyan          = "#B4F9F8"
            brightWhite         = "#E0E6FF"
        }
    )
} | ConvertTo-Json -Depth 5
[System.IO.File]::WriteAllText($WtFragmentPath, $WtFragment, [System.Text.UTF8Encoding]::new($false))
Write-Host "[colab-tui] Installed Windows Terminal Acrylic profile at $WtFragmentPath"

# Create Start Menu and Desktop shortcuts (prefer Windows Terminal for 24-bit Arch color + Acrylic)
$WtCmd = Get-Command wt.exe -ErrorAction SilentlyContinue
$WshShell = New-Object -ComObject WScript.Shell
$StartMenuShortcut = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\colab-tui.lnk"
$DesktopShortcut = Join-Path $env:USERPROFILE "Desktop\colab-tui.lnk"

foreach ($ShortcutPath in @($StartMenuShortcut, $DesktopShortcut)) {
    $Shortcut = $WshShell.CreateShortcut($ShortcutPath)
    if ($WtCmd) {
        $Shortcut.TargetPath = $WtCmd.Source
        $Shortcut.Arguments = '-w new -p "termi-colab" --title "termi-colab"'
    } else {
        $Shortcut.TargetPath = $TargetExe
        $Shortcut.Arguments = ""
    }
    $Shortcut.WorkingDirectory = $env:USERPROFILE
    $Shortcut.IconLocation = "$TargetExe,0"
    $Shortcut.Description = "Arch-style Google Colab GPU TUI"
    $Shortcut.Save()
}

# Register in Windows Apps & Features (per-user HKCU)
$RegPath = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\colab-tui"
New-Item -Path $RegPath -Force | Out-Null
$UninstallScript = Join-Path $InstallDir "uninstall.ps1"
Set-ItemProperty -Path $RegPath -Name "DisplayName" -Value "colab-tui"
Set-ItemProperty -Path $RegPath -Name "DisplayVersion" -Value "0.1.0"
Set-ItemProperty -Path $RegPath -Name "Publisher" -Value "vivinarya"
Set-ItemProperty -Path $RegPath -Name "InstallLocation" -Value $InstallDir
Set-ItemProperty -Path $RegPath -Name "DisplayIcon" -Value $TargetExe
Set-ItemProperty -Path $RegPath -Name "UninstallString" -Value "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$UninstallScript`""
Set-ItemProperty -Path $RegPath -Name "NoModify" -Value 1 -Type DWord
Set-ItemProperty -Path $RegPath -Name "NoRepair" -Value 1 -Type DWord

Write-Host "[colab-tui] Installed to $TargetExe"
Write-Host "[colab-tui] Shortcuts created on Desktop and Start Menu."
