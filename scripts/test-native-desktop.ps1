# Requires a disposable GitHub-hosted Windows interactive STA guest.
# No desktop, clipboard, hotkey, input, user data or credential access here.
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [Parameter(Mandatory = $true)][string]$Output
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Test-NativeDesktopGuestGuard {
    param(
        [string]$GitHubActions,
        [string]$RunnerEnvironment,
        [string]$RunnerOs,
        [string]$RunnerTemp,
        [bool]$UserInteractive,
        [int]$SessionId,
        [string]$ApartmentState
    )
    if ($GitHubActions -cne 'true' -or $RunnerEnvironment -cne 'github-hosted' -or $RunnerOs -cne 'Windows') { return $false }
    if ([string]::IsNullOrWhiteSpace($RunnerTemp) -or $RunnerTemp -match '[\x00-\x1f"]') { return $false }
    $driveAbsolute = $RunnerTemp -match '^[A-Za-z]:[\\/][^"]*'
    $uncAbsolute = $RunnerTemp -match '^\\\\[^\\/]+[\\/][^\\/]+'
    if (-not ($driveAbsolute -or $uncAbsolute)) { return $false }
    if (-not (Test-Path -LiteralPath $RunnerTemp -PathType Container)) { return $false }
    return ($UserInteractive -and $SessionId -gt 0 -and $ApartmentState -ceq 'STA')
}

if ($MyInvocation.InvocationName -eq '.') { return }

$script:ExitGuard = 2
$script:ExitInput = 3
$script:ExitTimeout = 4
$script:ExitProgram = 5
$script:ExitRejection = 6
$script:ExitCleanup = 7
$script:LockExitCode = 32
$script:ReadyTimeoutMs = 90000
$script:ExitTimeoutMs = 30000
$script:BoolFields = @('captureOff', 'ignoredAfterPause', 'captured', 'deduplicated', 'searched', 'copied', 'pasted', 'writebackSuppressed', 'localeSaved', 'cancelled', 'visible', 'searchFocused', 'repeatHotkey', 'preeditBlocked')
$script:owned = [System.Collections.Generic.List[Diagnostics.Process]]::new()
$script:root = $null
$script:tmpOutput = $null
$script:failure = $null

function Fail([string]$Category, [int]$Code) {
    throw ("NATIVE_DESKTOP_FAIL:" + $Category + ":" + $Code)
}

function Test-ReadyEvidence([object]$Evidence, [bool]$ExpectRecovered) {
    if ($Evidence -isnot [System.Collections.IDictionary]) { return $false }
    foreach ($key in $script:BoolFields) {
        if ($Evidence[$key] -isnot [bool] -or $Evidence[$key] -ne $true) { return $false }
    }
    $count = $Evidence['count']
    if (($count -isnot [int] -and $count -isnot [long]) -or $count -ne 1) { return $false }
    if ($Evidence['recovered'] -isnot [bool] -or $Evidence['recovered'] -ne $ExpectRecovered) { return $false }
    return $true
}

function Start-Guest([string]$ExePath, [string]$Root) {
    $info = [Diagnostics.ProcessStartInfo]::new($ExePath)
    $info.ArgumentList.Add('--desktop-guest')
    $info.ArgumentList.Add($Root)
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.CreateNoWindow = $true
    $p = [Diagnostics.Process]::Start($info)
    # ReadToEndAsync needs no PowerShell runspace on a background callback.
    $null = $p.StandardOutput.ReadToEndAsync()
    $p | Add-Member -NotePropertyName StageLog -NotePropertyValue $p.StandardError.ReadToEndAsync()
    $script:owned.Add($p)
    return $p
}

function Wait-GuestExit([Diagnostics.Process]$Process, [int]$TimeoutMs, [string]$Category) {
    if (-not $Process.WaitForExit($TimeoutMs)) { Fail $Category $script:ExitTimeout }
    $Process.Refresh()
    return [int]$Process.ExitCode
}

function Wait-Ready([Diagnostics.Process]$Process, [string]$Root, [int]$TimeoutMs, [bool]$ExpectRecovered) {
    $path = Join-Path $Root 'ready.json'
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        if ([IO.File]::Exists($path)) {
            $ev = $null
            try { $ev = [IO.File]::ReadAllText($path) | ConvertFrom-Json -AsHashtable -ErrorAction Stop } catch { }
            if (Test-ReadyEvidence $ev $ExpectRecovered) {
                if ($Process.HasExited) { return 'exited' }
                return 'ok'
            }
            if ($null -ne $ev) { return 'invalid' }
        }
        if ($Process.HasExited) {
            $stage = [regex]::Match($Process.StageLog.Result, '(?m)^DESKTOP_STAGE ([0-9]{1,2})\r?$')
            if ($stage.Success) { [Console]::Error.WriteLine('DESKTOP_STAGE ' + $stage.Groups[1].Value) }
            $paste = [regex]::Match($Process.StageLog.Result, '(?m)^DESKTOP_PASTE hidden=(true|false) original=(true|false) delivered=(true|false)\r?$')
            if ($paste.Success) { [Console]::Error.WriteLine($paste.Value.Trim()) }
            return 'exited'
        }
        Start-Sleep -Milliseconds 100
    }
    return 'timeout'
}

try {
    $sessionId = (Get-Process -Id $PID).SessionId
    if (-not (Test-NativeDesktopGuestGuard -GitHubActions $env:GITHUB_ACTIONS -RunnerEnvironment $env:RUNNER_ENVIRONMENT -RunnerOs $env:RUNNER_OS -RunnerTemp $env:RUNNER_TEMP -UserInteractive ([Environment]::UserInteractive) -SessionId $sessionId -ApartmentState ([Threading.Thread]::CurrentThread.GetApartmentState().ToString()))) {
        Fail 'guard' $script:ExitGuard
    }
    if (-not [IO.Path]::IsPathFullyQualified($Exe) -or -not [IO.File]::Exists($Exe)) { Fail 'input' $script:ExitInput }
    $exePath = (Resolve-Path -LiteralPath $Exe).Path
    $outputPath = [IO.Path]::GetFullPath($Output)
    if (-not [IO.Directory]::Exists([IO.Path]::GetDirectoryName($outputPath)) -or [IO.File]::Exists($outputPath)) { Fail 'output' $script:ExitInput }

    $runnerRoot = (Resolve-Path -LiteralPath $env:RUNNER_TEMP).Path.TrimEnd('\', '/')
    $root = Join-Path $runnerRoot ('paste3000-native-desktop-' + [guid]::NewGuid().ToString('N'))
    if (-not $root.StartsWith($runnerRoot + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase) -or [IO.Directory]::Exists($root)) { Fail 'root' $script:ExitInput }
    $script:root = $root
    [void][IO.Directory]::CreateDirectory($root)

    $p1 = Start-Guest $exePath $root
    $state = Wait-Ready $p1 $root $script:ReadyTimeoutMs $false
    if ($state -ne 'ok') { Fail $state $script:ExitProgram }

    $firstEvidence = [IO.File]::ReadAllText((Join-Path $root 'ready.json')) | ConvertFrom-Json -AsHashtable
    if (!(Test-ReadyEvidence $firstEvidence $false)) { Fail 'first-evidence' $script:ExitProgram }
    # Same command, same root: the directory lock must reject the second process with code 32.
    $p2 = Start-Guest $exePath $root
    $dupCode = Wait-GuestExit $p2 $script:ExitTimeoutMs 'duplicate-timeout'
    $p1.Refresh()
    if ($dupCode -ne $script:LockExitCode -or $p1.HasExited -or -not [IO.File]::Exists((Join-Path $root 'ready.json'))) {
        Fail 'exclusive' $script:ExitRejection
    }
    $exclusive = $true

    [IO.File]::WriteAllText((Join-Path $root 'stop'), '')
    if ((Wait-GuestExit $p1 $script:ExitTimeoutMs 'clean-exit-timeout') -ne 0) { Fail 'clean-exit' $script:ExitProgram }
    $cleanExit = $true

    Remove-Item -LiteralPath (Join-Path $root 'ready.json'), (Join-Path $root 'stop') -Force -ErrorAction Stop
    $p3 = Start-Guest $exePath $root
    $state = Wait-Ready $p3 $root $script:ReadyTimeoutMs $true
    if ($state -ne 'ok') { Fail ('reopen-' + $state) $script:ExitProgram }
    $secondEvidence = [IO.File]::ReadAllText((Join-Path $root 'ready.json')) | ConvertFrom-Json -AsHashtable
    if (!(Test-ReadyEvidence $secondEvidence $true)) { Fail 'reopen-evidence' $script:ExitProgram }
    $reopened = $true
    $recovered = $secondEvidence['recovered']

    [IO.File]::WriteAllText((Join-Path $root 'stop'), '')
    if ((Wait-GuestExit $p3 $script:ExitTimeoutMs 'reopen-exit-timeout') -ne 0) { Fail 'reopen-clean-exit' $script:ExitProgram }

    $nativeDir = Join-Path $root 'Paste3000-Native'
    $settingsPath = Join-Path $nativeDir 'settings.json'
    if (-not ([IO.Directory]::Exists($nativeDir) -and [IO.File]::Exists((Join-Path $nativeDir 'history.sqlite3')) -and [IO.File]::Exists($settingsPath))) {
        Fail 'native-files' $script:ExitProgram
    }

    # Corrupt the synthetic settings; do not repair it afterwards.
    Remove-Item -LiteralPath (Join-Path $root 'ready.json'), (Join-Path $root 'stop') -Force -ErrorAction Stop
    [IO.File]::WriteAllText($settingsPath, '{')
    $p4 = Start-Guest $exePath $root
    $badCode = Wait-GuestExit $p4 $script:ExitTimeoutMs 'invalid-settings-timeout'
    Start-Sleep -Milliseconds 300
    if ($badCode -ne $script:LockExitCode -or [IO.File]::Exists((Join-Path $root 'ready.json'))) {
        Fail 'invalid-settings' $script:ExitRejection
    }
    $invalidSettingsRejected = $true

    $evidence = [ordered]@{
        count = $secondEvidence['count']
        exclusive = $exclusive
        reopened = $reopened
        invalidSettingsRejected = $invalidSettingsRejected
        cleanExit = $cleanExit
        recovered = $recovered
        nativeFilesPresent = $true
    }
    foreach ($key in $script:BoolFields) {
        $evidence[$key] = $firstEvidence[$key] -and $secondEvidence[$key]
    }
    $script:tmpOutput = $outputPath + '.tmp.' + [guid]::NewGuid().ToString('N')
    [IO.File]::WriteAllText($script:tmpOutput, ($evidence | ConvertTo-Json -Depth 3), [Text.UTF8Encoding]::new($false))
    [IO.File]::Move($script:tmpOutput, $outputPath, $false)
    $script:tmpOutput = $null
    Write-Output 'PASS native desktop evidence'
} catch {
    $match = [regex]::Match([string]$_.Exception.Message, '^NATIVE_DESKTOP_FAIL:([a-z-]+):(\d+)$')
    if ($match.Success) {
        $script:failure = @{ Category = $match.Groups[1].Value; Code = [int]$match.Groups[2].Value }
    } else {
        $script:failure = @{ Category = 'unexpected'; Code = $script:ExitProgram }
    }
} finally {
    $cleanupOk = $true
    foreach ($proc in $script:owned) {
        try {
            $proc.Refresh()
            if (-not $proc.HasExited) {
                $proc.Kill($true)
                [void]$proc.WaitForExit(5000)
            }
        } catch { $cleanupOk = $false }
    }
    if ($null -ne $script:root) {
        try { if ([IO.Directory]::Exists($script:root)) { [IO.Directory]::Delete($script:root, $true) } } catch { $cleanupOk = $false }
    }
    if ($null -ne $script:tmpOutput) {
        try { if ([IO.File]::Exists($script:tmpOutput)) { [IO.File]::Delete($script:tmpOutput) } } catch { $cleanupOk = $false }
    }
    if (-not $cleanupOk -and $null -eq $script:failure) {
        $script:failure = @{ Category = 'cleanup'; Code = $script:ExitCleanup }
    }
}

if ($null -ne $script:failure) {
    Write-Output ('FAIL ' + $script:failure.Category)
    exit $script:failure.Code
}
exit 0
