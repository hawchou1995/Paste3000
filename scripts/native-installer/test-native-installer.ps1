param(
    [Parameter(Mandatory = $true)][string]$InstallerPath,
    [string]$SourceExePath,
    [string]$ExpectedExeSha256,
    [string]$Version = '0.6.0-alpha.29',
    [string]$ReportPath,
    [switch]$KeepInstalled
)
$ErrorActionPreference = 'Stop'

# Disposable GitHub-hosted Windows x64 runner only; never run against a developer desktop.
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') {
    throw 'Native installer acceptance is restricted to a disposable GitHub-hosted Windows runner.'
}
if (-not [Environment]::Is64BitOperatingSystem -or -not [Environment]::Is64BitProcess) {
    throw 'Native installer acceptance requires a 64-bit Windows host and 64-bit pwsh.'
}

$ProductName = 'Paste3000 Native Alpha'
$AppId = 'Paste3000.Native.Alpha'
$UninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Paste3000-Native-Alpha'
$ExeName = 'Paste3000-Native-Alpha.exe'
$LaunchArgs = '--desktop'
$ShortcutDir = Join-Path ([Environment]::GetFolderPath('Programs')) 'Paste3000 Native Alpha'
$ShortcutPath = Join-Path $ShortcutDir 'Paste3000 Native Alpha.lnk'
$InstallDir = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Programs\Paste3000-Native-Alpha'
$InstalledExe = Join-Path $InstallDir $ExeName
$Uninstaller = Join-Path $InstallDir 'uninstall.exe'
$NativeDataDir = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Paste3000-Native'
$SentinelName = 'keep-non-owned-file.txt'
$SentinelPath = Join-Path $InstallDir $SentinelName
$SentinelText = 'non-owned sentinel must survive uninstall'

function Assert-Condition([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Get-FileSha256([string]$Path) {
    Assert-Condition (Test-Path -LiteralPath $Path -PathType Leaf) "Missing file for SHA256: $Path"
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Assert-MzPe([string]$Path) {
    $bytes = [IO.File]::ReadAllBytes($Path)
    Assert-Condition ($bytes.Length -ge 0x40 -and $bytes[0] -eq 0x4D -and $bytes[1] -eq 0x5A) "Not a PE executable: $Path"
    $pe = [BitConverter]::ToInt32($bytes, 0x3C)
    Assert-Condition ($pe -ge 0 -and ($pe + 0x18) -le $bytes.Length) "Invalid PE header offset: $Path"
    Assert-Condition ($bytes[$pe] -eq 0x50 -and $bytes[$pe + 1] -eq 0x45 -and $bytes[$pe + 2] -eq 0 -and $bytes[$pe + 3] -eq 0) "Missing PE signature: $Path"
    return ,$bytes
}

function Assert-PeX64([string]$Path) {
    $bytes = Assert-MzPe $Path
    $pe = [BitConverter]::ToInt32($bytes, 0x3C)
    $machine = [BitConverter]::ToUInt16($bytes, $pe + 4)
    Assert-Condition ($machine -eq 0x8664) "Expected x64 PE32+ executable, got machine 0x$($machine.ToString('X4')): $Path"
}

function Get-DefaultProductSnapshot {
    $entries = @()
    foreach ($pattern in @(
        'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*'
        'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*'
        'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*'
    )) {
        foreach ($item in Get-ItemProperty -Path $pattern -ErrorAction SilentlyContinue) {
            if ($item.DisplayName -eq 'PasteAtlas' -or $item.DisplayName -eq 'Paste3000') {
                $entries += [pscustomobject]@{
                    Path            = [string]$item.PSPath
                    DisplayName     = [string]$item.DisplayName
                    DisplayVersion  = [string]$item.DisplayVersion
                    InstallLocation = [string]$item.InstallLocation
                }
            }
        }
    }
    $defaultDir = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Programs\PasteAtlas'
    return [pscustomobject]@{
        UninstallEntries = @($entries | Sort-Object Path, DisplayName)
        DefaultDirExists = (Test-Path -LiteralPath $defaultDir)
        NativeDataExists = (Test-Path -LiteralPath $NativeDataDir)
    }
}

function Get-AutostartSnapshot {
    $snapshot = [ordered]@{}
    foreach ($path in @(
        'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
        'HKCU:\Software\Microsoft\Windows\CurrentVersion\RunOnce'
        'HKLM:\Software\Microsoft\Windows\CurrentVersion\Run'
        'HKLM:\Software\Microsoft\Windows\CurrentVersion\RunOnce'
    )) {
        $props = Get-ItemProperty -Path $path -ErrorAction SilentlyContinue
        if ($null -eq $props) {
            $snapshot[$path] = @()
        } else {
            $snapshot[$path] = @($props.PSObject.Properties.Name | Where-Object { $_ -notlike 'PS*' } | Sort-Object)
        }
    }
    return $snapshot
}

function Get-OwnUninstallEntry {
    $item = Get-ItemProperty -LiteralPath $UninstallKey -ErrorAction SilentlyContinue
    if ($null -eq $item) { return $null }
    return [pscustomobject]@{
        DisplayName         = [string]$item.DisplayName
        DisplayVersion      = [string]$item.DisplayVersion
        Publisher           = [string]$item.Publisher
        AppId               = [string]$item.AppId
        InstallLocation     = [string]$item.InstallLocation
        UninstallString     = [string]$item.UninstallString
        QuietUninstallString = [string]$item.QuietUninstallString
        NoModify            = $item.NoModify
        NoRepair            = $item.NoRepair
    }
}

function Invoke-SilentExe([string]$Path) {
    Assert-Condition (Test-Path -LiteralPath $Path -PathType Leaf) "Missing executable: $Path"
    $process = Start-Process -FilePath $Path -ArgumentList '/S' -WindowStyle Hidden -Wait -PassThru
    Assert-Condition ($process.ExitCode -eq 0) "$Path exited with $($process.ExitCode) under /S"
}

function Assert-InstallState {
    $entry = Get-OwnUninstallEntry
    Assert-Condition ($null -ne $entry) 'Missing per-user uninstall registration.'
    Assert-Condition ($entry.DisplayName -ceq $ProductName) "Unexpected DisplayName: $($entry.DisplayName)"
    Assert-Condition ($entry.DisplayVersion -ceq $Version) "Unexpected DisplayVersion: $($entry.DisplayVersion)"
    Assert-Condition ($entry.AppId -ceq $AppId) "Unexpected AppId: $($entry.AppId)"
    $normalizedLocation = $entry.InstallLocation.Trim('"')
    Assert-Condition ($normalizedLocation -ieq $InstallDir) "Unexpected InstallLocation: $($entry.InstallLocation)"
    Assert-Condition ($entry.UninstallString -eq "`"$InstallDir\uninstall.exe`"") 'Unexpected UninstallString.'
    Assert-Condition ($entry.QuietUninstallString -eq "`"$InstallDir\uninstall.exe`" /S") 'Unexpected QuietUninstallString.'
    Assert-Condition ([int]$entry.NoModify -eq 1 -and [int]$entry.NoRepair -eq 1) 'NoModify/NoRepair flags missing.'

    Assert-Condition (Test-Path -LiteralPath $InstalledExe -PathType Leaf) "Missing installed exe: $InstalledExe"
    Assert-Condition (Test-Path -LiteralPath $Uninstaller -PathType Leaf) "Missing uninstaller: $Uninstaller"
    Assert-Condition ((Get-FileSha256 $InstalledExe) -ceq $ExpectedExeSha256) 'Installed exe SHA256 mismatch.'

    Assert-Condition (Test-Path -LiteralPath $ShortcutPath -PathType Leaf) "Missing shortcut: $ShortcutPath"
    $shell = New-Object -ComObject WScript.Shell
    $shortcut = $shell.CreateShortcut($ShortcutPath)
    Assert-Condition ($shortcut.TargetPath -ieq $InstalledExe) "Shortcut target mismatch: $($shortcut.TargetPath)"
    Assert-Condition ($shortcut.Arguments -ceq $LaunchArgs) "Shortcut arguments mismatch: $($shortcut.Arguments)"
    Assert-Condition ($shortcut.WorkingDirectory -ieq $InstallDir) "Shortcut working directory mismatch: $($shortcut.WorkingDirectory)"
    return $entry
}

$InstallerPath = (Resolve-Path -LiteralPath $InstallerPath).Path
Assert-Condition (Test-Path -LiteralPath $InstallerPath -PathType Leaf) 'Installer not found.'
Assert-MzPe $InstallerPath | Out-Null
$installerSha256 = Get-FileSha256 $InstallerPath

if ([string]::IsNullOrWhiteSpace($ExpectedExeSha256)) {
    Assert-Condition (-not [string]::IsNullOrWhiteSpace($SourceExePath)) 'Provide -ExpectedExeSha256 or -SourceExePath.'
    $SourceExePath = (Resolve-Path -LiteralPath $SourceExePath).Path
    Assert-PeX64 $SourceExePath
    $ExpectedExeSha256 = Get-FileSha256 $SourceExePath
} else {
    $ExpectedExeSha256 = $ExpectedExeSha256.Trim().ToLowerInvariant()
    Assert-Condition ($ExpectedExeSha256 -cmatch '^[0-9a-f]{64}$') 'ExpectedExeSha256 must be a 64-character lowercase hex digest.'
    if (-not [string]::IsNullOrWhiteSpace($SourceExePath)) {
        $SourceExePath = (Resolve-Path -LiteralPath $SourceExePath).Path
        Assert-PeX64 $SourceExePath
        Assert-Condition ((Get-FileSha256 $SourceExePath) -ceq $ExpectedExeSha256) 'Source exe SHA256 does not match -ExpectedExeSha256.'
    }
}

# Remove a previous own installation only when its location matches this exact per-user directory.
$preEntry = Get-OwnUninstallEntry
if ($null -ne $preEntry) {
    Assert-Condition ($preEntry.InstallLocation.Trim('"') -ieq $InstallDir) 'Existing own registration points outside the expected install directory.'
    Assert-Condition (Test-Path -LiteralPath $Uninstaller -PathType Leaf) 'Existing own registration has no uninstaller.'
    Invoke-SilentExe $Uninstaller
    Assert-Condition ($null -eq (Get-OwnUninstallEntry)) 'Pre-cleanup uninstall failed.'
    Assert-Condition (-not (Test-Path -LiteralPath $InstalledExe)) 'Pre-cleanup left the own exe.'
}
Assert-Condition ($null -eq (Get-OwnUninstallEntry)) 'Runner is not clean for the own product.'
Assert-Condition (-not (Test-Path -LiteralPath $ShortcutPath)) 'Runner already has the own shortcut.'

$beforeDefault = Get-DefaultProductSnapshot
$beforeAutostart = Get-AutostartSnapshot | ConvertTo-Json -Compress -Depth 6

Invoke-SilentExe $InstallerPath
$null = Assert-InstallState

if (-not $KeepInstalled) {
    [IO.File]::WriteAllText($SentinelPath, $SentinelText, [Text.Encoding]::UTF8)
    $sentinelSha = Get-FileSha256 $SentinelPath

    # Reinstall over the existing own installation: no duplicate registration, no SHA drift.
    Invoke-SilentExe $InstallerPath
    $null = Assert-InstallState
    Assert-Condition ((Get-FileSha256 $SentinelPath) -ceq $sentinelSha) 'Reinstall removed or altered a non-owned file.'

    Invoke-SilentExe $Uninstaller
    Assert-Condition ($null -eq (Get-OwnUninstallEntry)) 'Uninstall left a registration entry.'
    Assert-Condition (-not (Test-Path -LiteralPath $InstalledExe -PathType Leaf)) 'Uninstall left the own exe.'
    Assert-Condition (-not (Test-Path -LiteralPath $Uninstaller -PathType Leaf)) 'Uninstall left uninstall.exe.'
    Assert-Condition (-not (Test-Path -LiteralPath $ShortcutPath -PathType Leaf)) 'Uninstall left the shortcut.'
    Assert-Condition (-not (Test-Path -LiteralPath $ShortcutDir -PathType Container) -or
        @(Get-ChildItem -LiteralPath $ShortcutDir -Force).Count -eq 0) 'Uninstall left shortcut directory contents.'
    Assert-Condition (Test-Path -LiteralPath $SentinelPath -PathType Leaf) 'Uninstall deleted a non-owned file.'
    Assert-Condition ((Get-FileSha256 $SentinelPath) -ceq $sentinelSha) 'Uninstall altered a non-owned file.'
    [IO.File]::Delete($SentinelPath)
} else {
    if (Test-Path -LiteralPath $SentinelPath -PathType Leaf) { [IO.File]::Delete($SentinelPath) }
}

$afterDefault = Get-DefaultProductSnapshot
Assert-Condition (($beforeDefault | ConvertTo-Json -Compress -Depth 6) -ceq ($afterDefault | ConvertTo-Json -Compress -Depth 6)) 'Default PasteAtlas or Paste3000-Native profile state changed.'
Assert-Condition ((Get-AutostartSnapshot | ConvertTo-Json -Compress -Depth 6) -ceq $beforeAutostart) 'Autostart registrations changed.'

if ([string]::IsNullOrWhiteSpace($ReportPath)) {
    $ReportPath = Join-Path $env:RUNNER_TEMP 'paste3000-native-installer-report/installer.json'
}
$reportDir = Split-Path -Parent $ReportPath
if (-not (Test-Path -LiteralPath $reportDir -PathType Container)) {
    [void][IO.Directory]::CreateDirectory($reportDir)
}

$report = [ordered]@{
    status               = $(if ($KeepInstalled) { 'keep-installed' } else { 'pass' })
    version              = $Version
    product_name         = $ProductName
    app_id               = $AppId
    install_dir          = $InstallDir
    installed_exe        = $InstalledExe
    launch_arguments     = $LaunchArgs
    shortcut             = $ShortcutPath
    uninstall_key        = $UninstallKey
    installer_sha256     = $installerSha256
    installed_exe_sha256 = $ExpectedExeSha256
    keep_installed       = [bool]$KeepInstalled
    checked              = @('runner-guard', 'silent-install', 'reinstall', 'shortcut-target-and-args',
                             'exe-sha256', 'uninstall-preserves-non-owned', 'no-autostart', 'coexistence')
}
[IO.File]::WriteAllText($ReportPath, ($report | ConvertTo-Json -Depth 6) + "`n", [Text.Encoding]::UTF8)
Write-Host "PASS native-installer $Version ($($report.status)) report=$ReportPath"
if ($KeepInstalled) {
    Write-Host "KEEP_INSTALLED_EXE=$InstalledExe"
    Write-Host "KEEP_INSTALLED_ARGS=$LaunchArgs"
}
