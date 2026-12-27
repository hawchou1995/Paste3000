param(
    [Parameter(Mandatory = $true)][string]$ExePath,
    [string]$Version = '0.6.0-alpha.29',
    [string]$OutputDirectory = (Join-Path $PSScriptRoot 'dist'),
    [string]$MakensisPath,
    [string]$IconPath,
    [string]$ExpectedExeSha256,
    [string]$ManifestPath
)
$ErrorActionPreference = 'Stop'

# Disposable GitHub-hosted Windows x64 runner only; never build on a developer desktop.
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') {
    throw 'Native installer build is restricted to a disposable GitHub-hosted Windows runner.'
}
if (-not [Environment]::Is64BitOperatingSystem -or -not [Environment]::Is64BitProcess) {
    throw 'Native installer build requires a 64-bit Windows host and 64-bit pwsh.'
}
if ($Version -notmatch '^\d+\.\d+\.\d+(?:-[\w.-]+)?$') {
    throw "Invalid candidate version: $Version"
}

function Assert-Condition([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Get-FileSha256([string]$Path) {
    Assert-Condition (Test-Path -LiteralPath $Path -PathType Leaf) "Missing file for SHA256: $Path"
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Assert-PeX64([string]$Path) {
    $bytes = [IO.File]::ReadAllBytes($Path)
    Assert-Condition ($bytes.Length -ge 0x40 -and $bytes[0] -eq 0x4D -and $bytes[1] -eq 0x5A) "Not a PE executable: $Path"
    $pe = [BitConverter]::ToInt32($bytes, 0x3C)
    Assert-Condition ($pe -ge 0 -and ($pe + 0x18) -le $bytes.Length) "Invalid PE header offset: $Path"
    Assert-Condition ($bytes[$pe] -eq 0x50 -and $bytes[$pe + 1] -eq 0x45 -and $bytes[$pe + 2] -eq 0 -and $bytes[$pe + 3] -eq 0) "Missing PE signature: $Path"
    $machine = [BitConverter]::ToUInt16($bytes, $pe + 4)
    Assert-Condition ($machine -eq 0x8664) "Expected x64 PE32+ executable, got machine 0x$($machine.ToString('X4')): $Path"
}

$makensis = $null
if (-not [string]::IsNullOrWhiteSpace($MakensisPath)) {
    Assert-Condition (Test-Path -LiteralPath $MakensisPath -PathType Leaf) "MakensisPath not found: $MakensisPath"
    $makensis = (Resolve-Path -LiteralPath $MakensisPath).Path
} else {
    $command = Get-Command makensis -ErrorAction SilentlyContinue
    Assert-Condition ($null -ne $command) 'makensis is not installed; preinstall NSIS on the runner (choco install nsis -y).'
    $makensis = $command.Source
}
$nsisVersionLine = (& $makensis '/VERSION' 2>&1 | Select-Object -First 1)
if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace([string]$nsisVersionLine)) {
    throw "makensis /VERSION failed for $makensis; preinstall NSIS on the runner (choco install nsis -y)."
}
$nsisVersion = ([string]$nsisVersionLine).Trim()

$ExePath = (Resolve-Path -LiteralPath $ExePath).Path
Assert-PeX64 $ExePath
$exeSha256 = Get-FileSha256 $ExePath
if (-not [string]::IsNullOrWhiteSpace($ExpectedExeSha256)) {
    Assert-Condition ($exeSha256 -ceq $ExpectedExeSha256.Trim().ToLowerInvariant()) 'Source exe SHA256 does not match -ExpectedExeSha256.'
}

$nsiPath = Join-Path $PSScriptRoot 'Paste3000-Native.nsi'
Assert-Condition (Test-Path -LiteralPath $nsiPath -PathType Leaf) "Missing NSIS script: $nsiPath"

if (-not (Test-Path -LiteralPath $OutputDirectory -PathType Container)) {
    [void][IO.Directory]::CreateDirectory($OutputDirectory)
}
$OutputDirectory = (Resolve-Path -LiteralPath $OutputDirectory).Path
$installerName = "Paste3000-Native-Alpha_${Version}_x64-setup.exe"
$installerPath = Join-Path $OutputDirectory $installerName
$stagingDir = Join-Path $env:RUNNER_TEMP 'paste3000-native-installer-staging'
if (-not (Test-Path -LiteralPath $stagingDir -PathType Container)) {
    [void][IO.Directory]::CreateDirectory($stagingDir)
}
$stagingExe = Join-Path $stagingDir 'Paste3000-Native-Alpha.exe'
Copy-Item -LiteralPath $ExePath -Destination $stagingExe -Force
Assert-Condition ((Get-FileSha256 $stagingExe) -ceq $exeSha256) 'Staged exe SHA256 mismatch.'

$makensisArgs = @(
    "/DPASTE3000_VERSION=$Version"
    "/DSTAGING_DIR=$stagingDir"
    "/DOUTPUT_FILE=$installerPath"
)
if (-not [string]::IsNullOrWhiteSpace($IconPath)) {
    $IconPath = (Resolve-Path -LiteralPath $IconPath).Path
    $makensisArgs += "/DICON_FILE=$IconPath"
}
$makensisArgs += $nsiPath

& $makensis @makensisArgs
Assert-Condition ($LASTEXITCODE -eq 0) "makensis exited with $LASTEXITCODE"
Assert-Condition (Test-Path -LiteralPath $installerPath -PathType Leaf) "makensis did not produce $installerPath"
$installerSha256 = Get-FileSha256 $installerPath

if ([string]::IsNullOrWhiteSpace($ManifestPath)) {
    $ManifestPath = Join-Path $OutputDirectory 'build-manifest.json'
}
$manifest = [ordered]@{
    version              = $Version
    product_name         = 'Paste3000 Native Alpha'
    app_id               = 'Paste3000.Native.Alpha'
    install_dir          = (Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Programs\Paste3000-Native-Alpha')
    shortcut             = (Join-Path (Join-Path ([Environment]::GetFolderPath('Programs')) 'Paste3000 Native Alpha') 'Paste3000 Native Alpha.lnk')
    launch_arguments     = '--desktop'
    installer_path       = $installerPath
    installer_sha256     = $installerSha256
    source_exe_path      = $ExePath
    installed_exe_sha256 = $exeSha256
    nsis_version         = $nsisVersion
    makensis_path        = $makensis
}
[IO.File]::WriteAllText($ManifestPath, ($manifest | ConvertTo-Json -Depth 6) + "`n", [Text.Encoding]::UTF8)
Write-Host "PASS native-installer-build $Version installer=$installerPath sha256=$installerSha256 exe_sha256=$exeSha256 manifest=$ManifestPath"
