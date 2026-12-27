# Slint native desktop acceptance for a disposable GitHub-hosted Windows runner.
# Parameters: -Exe (absolute installed native exe), -OutDir (temporary evidence dir).
# Runs the installed exe with --desktop only inside a synthetic LOCALAPPDATA profile.
# Never uses the local interactive desktop, real clipboard, real profile or accounts.
param(
    [string]$Exe,
    [string]$OutDir,
    [switch]$ProvisionChineseIme
)
$ErrorActionPreference = 'Stop'

function Test-SlintDesktopGuestGuard {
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
    return ($UserInteractive -and $SessionId -gt 0 -and $ApartmentState -ceq 'STA')
}

function Test-SlintPathWithinBase {
    param([string]$Path, [string]$Base)
    if ([string]::IsNullOrWhiteSpace($Path) -or [string]::IsNullOrWhiteSpace($Base)) { return $false }
    if (($Path.Replace([char]92, [char]47) -notmatch '^[A-Za-z]:/') -or ($Base.Replace([char]92, [char]47) -notmatch '^[A-Za-z]:/')) { return $false }
    $full = [IO.Path]::GetFullPath($Path).TrimEnd('\', '/')
    $root = [IO.Path]::GetFullPath($Base).TrimEnd('\', '/')
    if ($full -ceq $root) { return $false }
    return $full.StartsWith($root + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)
}

function Select-SlintChineseImeLayout {
    param([object[]]$Layouts)
    $chinese = @(0x0804, 0x0404, 0x0c04, 0x1004, 0x1404)
    $candidates = @()
    if ($null -ne $Layouts) {
        foreach ($layout in $Layouts) {
            if ($null -eq $layout) { continue }
            if ([bool]$layout['IsIme'] -and ([int]$layout['LangId'] -in $chinese)) { $candidates += $layout }
        }
    }
    if ($candidates.Count -eq 0) { return $null }
    $sorted = @($candidates | Sort-Object @{ Expression = { if ([int]$_['LangId'] -eq 0x0804) { 0 } else { 1 } } }, @{ Expression = { [int]$_['LangId'] } })
    return $sorted[0]
}

# UIA exposes the uncommitted Slint preedit including separators inserted by Microsoft Pinyin.
function Test-SegmentedPinyin {
    param([string]$Text, [string]$Letters, [string]$Prior)
    if (-not $Text.StartsWith($Prior, [StringComparison]::Ordinal)) { return $false }
    $part = $Text.Substring($Prior.Length)
    return ($part -cmatch "^[a-z]+('[a-z]+)+$" -and $part.Replace("'", '') -ceq $Letters)
}

function Test-RefocusCommit {
    param([string]$Before, [string]$After)
    return ($Before -ceq '你好' -and $After -ceq '你好世界')
}

function Test-NumberedChoice {
    param([string]$First, [string]$Second, [string]$One, [string]$Two)
    return ((Test-SegmentedPinyin $First 'nihao' '') -and $First -ceq $Second -and
        $One -cmatch '^[\u3400-\u9fff]+$' -and $Two -cmatch '^[\u3400-\u9fff]+$' -and $One -cne $Two)
}

function Get-SlintTextEvidence {
    param([string]$Text)
    $chars = 0
    $han = 0
    $asciiLetters = 0
    $nonAscii = 0
    if ($null -ne $Text) {
        foreach ($ch in $Text.ToCharArray()) {
            $chars++
            $code = [int]$ch
            if ($code -gt 127) { $nonAscii++ }
            if (($code -ge 0x41 -and $code -le 0x5A) -or ($code -ge 0x61 -and $code -le 0x7A)) { $asciiLetters++ }
            if (($code -ge 0x3400 -and $code -le 0x4DBF) -or ($code -ge 0x4E00 -and $code -le 0x9FFF) -or ($code -ge 0xF900 -and $code -le 0xFAFF)) { $han++ }
        }
    }
    return [ordered]@{ chars = $chars; han = $han; asciiLetters = $asciiLetters; nonAscii = $nonAscii }
}

function Test-SlintKnownImeWindow {
    param([string]$ProcessName, [string]$ClassName, [string]$Title)
    $proc = ''
    if ($null -ne $ProcessName) { $proc = $ProcessName.ToLowerInvariant() }
    $cls = ''
    if ($null -ne $ClassName) { $cls = $ClassName }
    $titleText = ''
    if ($null -ne $Title) { $titleText = $Title }
    if ($proc -in @('chsime.exe', 'textinputhost.exe', 'ctfmon.exe', 'inputapp.exe', 'microsoft.ime.uimanager.exe')) { return $true }
    if ($cls -ceq 'IME') { return $true }
    if ($cls -ceq 'Windows.UI.Core.CoreWindow' -and $titleText -match '(?i)input|ime|pinyin|text|输入|拼音') { return $true }
    return $false
}

function Resolve-SlintImeReport {
    param([System.Collections.IDictionary]$Evidence)

    $layoutAvailable = [bool]$Evidence['layoutAvailable']
    $layoutActivated = [bool]$Evidence['layoutActivated']
    $defaultFocus = [bool]$Evidence['defaultFocus']
    $focusObserved = [bool]$Evidence['focusObserved']
    $inputFocusReady = [bool]$Evidence['inputFocusReady']
    $uiaAvailable = [bool]$Evidence['uiaAvailable']
    $preeditVisualAvailable = [bool]$Evidence['preeditVisualAvailable']
    $preeditVisualChanged = [int]$Evidence['preeditVisualChanged']
    $preeditUiaChanged = [bool]$Evidence['preeditUiaChanged']
    $preeditHan = [int]$Evidence['preeditHan']
    $asciiDirectInput = [bool]$Evidence['asciiDirectInput']
    $compositionLength = [int]$Evidence['compositionLength']
    $candidateWindowVisible = [bool]$Evidence['candidateWindowVisible']
    $candidateWindowKnown = [bool]$Evidence['candidateWindowKnown']
    $candidateShotNonBlank = [bool]$Evidence['candidateShotNonBlank']
    $numberedChoice = [bool]$Evidence['numberedChoice']
    $commitUiaAvailable = [bool]$Evidence['commitUiaAvailable']
    $commitHan = [int]$Evidence['commitHan']
    $commitAsciiLetters = [int]$Evidence['commitAsciiLetters']
    $commitChanged = [bool]$Evidence['commitChanged']
    $blurObserved = [bool]$Evidence['blurObserved']
    $refocusForeground = [bool]$Evidence['refocusForeground']
    $refocusPreedit = [bool]$Evidence['refocusPreedit']
    $refocusPreeditIsolated = [bool]$Evidence['refocusPreeditIsolated']
    $refocusCandidate = [bool]$Evidence['refocusCandidate']
    $refocusHan = [int]$Evidence['refocusHan']
    $refocusAppended = [bool]$Evidence['refocusAppended']

    $items = [ordered]@{}
    if (-not $layoutAvailable) { $items['layout'] = @{ status = 'unavailable'; reason = 'no-chinese-ime-layout' } }
    elseif (-not $layoutActivated) { $items['layout'] = @{ status = 'blocked'; reason = 'ime-layout-switch-failed' } }
    else { $items['layout'] = @{ status = 'pass'; reason = 'ime-layout-active' } }

    if ($defaultFocus) { $items['focus'] = @{ status = 'pass'; reason = 'default-focus' } }
    elseif (-not $focusObserved) { $items['focus'] = @{ status = 'unavailable'; reason = 'focus-observation-unavailable' } }
    else { $items['focus'] = @{ status = 'fail'; reason = 'default-focus-not-acquired' } }

    $lineEditSignal = ($preeditVisualChanged -gt 0) -or $preeditUiaChanged
    $imeSignal = ($compositionLength -gt 0) -or $candidateWindowVisible -or $preeditUiaChanged
    if ($items['layout'].status -ne 'pass') { $items['preedit'] = @{ status = 'unavailable'; reason = 'ime-layout-unavailable' } }
    elseif (-not $inputFocusReady) { $items['preedit'] = @{ status = 'blocked'; reason = 'line-edit-focus-unavailable' } }
    elseif ($asciiDirectInput) { $items['preedit'] = @{ status = 'fail'; reason = 'ascii-direct-input' } }
    elseif (-not $preeditVisualAvailable -and -not $uiaAvailable) { $items['preedit'] = @{ status = 'unavailable'; reason = 'preedit-observation-unavailable' } }
    elseif (-not $lineEditSignal) { $items['preedit'] = @{ status = 'fail'; reason = 'no-preedit-observed' } }
    elseif (-not $imeSignal) { $items['preedit'] = @{ status = 'fail'; reason = 'preedit-without-ime-composition' } }
    elseif ($uiaAvailable -and $preeditHan -gt 0) { $items['preedit'] = @{ status = 'fail'; reason = 'preedit-not-isolated' } }
    else { $items['preedit'] = @{ status = 'pass'; reason = 'preedit-observed' } }

    if ($items['layout'].status -ne 'pass') { $items['candidate'] = @{ status = 'unavailable'; reason = 'ime-layout-unavailable' } }
    elseif (-not $inputFocusReady) { $items['candidate'] = @{ status = 'blocked'; reason = 'line-edit-focus-unavailable' } }
    elseif ($items['preedit'].status -ne 'pass') { $items['candidate'] = @{ status = 'unavailable'; reason = 'composition-not-established' } }
    elseif ($candidateWindowVisible -and $candidateWindowKnown -and $candidateShotNonBlank) { $items['candidate'] = @{ status = 'pass'; reason = 'candidate-window-visible' } }
    elseif ($numberedChoice) { $items['candidate'] = @{ status = 'pass'; reason = 'two-distinct-numbered-commits' } }
    elseif ($candidateWindowVisible -and $candidateWindowKnown) { $items['candidate'] = @{ status = 'unavailable'; reason = 'candidate-screenshot-unavailable' } }
    elseif ($candidateWindowVisible) { $items['candidate'] = @{ status = 'unavailable'; reason = 'candidate-window-unclassified' } }
    else { $items['candidate'] = @{ status = 'unavailable'; reason = 'candidate-ui-not-observed' } }

    if ($items['layout'].status -ne 'pass') { $items['commit'] = @{ status = 'unavailable'; reason = 'ime-layout-unavailable' } }
    elseif (-not $inputFocusReady) { $items['commit'] = @{ status = 'blocked'; reason = 'line-edit-focus-unavailable' } }
    elseif ($items['preedit'].status -ne 'pass') { $items['commit'] = @{ status = 'unavailable'; reason = 'composition-not-established' } }
    elseif (-not $commitUiaAvailable) { $items['commit'] = @{ status = 'unavailable'; reason = 'text-readback-unavailable' } }
    elseif ($commitHan -gt 0 -and $commitAsciiLetters -eq 0 -and $commitChanged) { $items['commit'] = @{ status = 'pass'; reason = 'han-committed' } }
    else { $items['commit'] = @{ status = 'fail'; reason = 'commit-not-han' } }

    if ($items['layout'].status -ne 'pass') { $items['refocus'] = @{ status = 'unavailable'; reason = 'ime-layout-unavailable' } }
    elseif ($items['commit'].status -ne 'pass') { $items['refocus'] = @{ status = 'unavailable'; reason = 'prior-commit-unavailable' } }
    elseif (-not $blurObserved) { $items['refocus'] = @{ status = 'blocked'; reason = 'blur-not-observed' } }
    elseif (-not $refocusForeground) { $items['refocus'] = @{ status = 'blocked'; reason = 'refocus-not-acquired' } }
    elseif (-not $refocusPreedit) { $items['refocus'] = @{ status = 'fail'; reason = 'refocus-preedit-missing' } }
    elseif (-not $refocusPreeditIsolated) { $items['refocus'] = @{ status = 'fail'; reason = 'refocus-preedit-not-isolated' } }
    elseif ($items['candidate'].status -eq 'pass' -and -not $refocusCandidate -and -not $numberedChoice) { $items['refocus'] = @{ status = 'fail'; reason = 'refocus-candidate-missing' } }
    elseif (-not $refocusAppended -or $refocusHan -le $commitHan) { $items['refocus'] = @{ status = 'fail'; reason = 'refocus-commit-not-appended' } }
    else { $items['refocus'] = @{ status = 'pass'; reason = 'refocus-input-verified' } }

    $order = @('layout', 'focus', 'preedit', 'candidate', 'commit', 'refocus')
    $statuses = @()
    foreach ($name in $order) { $statuses += [string]$items[$name]['status'] }
    if ($statuses -contains 'fail') { $overall = 'fail' }
    elseif ($statuses -contains 'blocked') { $overall = 'blocked' }
    elseif ($statuses -contains 'unavailable') { $overall = 'unavailable' }
    else { $overall = 'pass' }
    $stage = 'complete'
    $reason = 'verified'
    foreach ($name in $order) {
        if ($items[$name]['status'] -ne 'pass') { $stage = $name; $reason = [string]$items[$name]['reason']; break }
    }
    return [ordered]@{ status = $overall; stage = $stage; reason = $reason; items = $items }
}

function Resolve-SlintDesktopReport {
    param([System.Collections.IDictionary]$Items)
    $order = @('launch', 'screenshot', 'controls', 'closeAndReopen', 'exitAndRelaunch')
    $statuses = @()
    foreach ($name in $order) {
        $entry = $Items[$name]
        if ($null -eq $entry) { $statuses += 'fail' } else { $statuses += [string]$entry['status'] }
    }
    if ($statuses -contains 'fail') { $overall = 'fail' }
    elseif ($statuses -contains 'blocked' -or $statuses -contains 'unavailable') { $overall = 'incomplete' }
    else { $overall = 'pass' }
    $stage = 'complete'
    $reason = 'verified'
    foreach ($name in $order) {
        $entry = $Items[$name]
        if ($null -eq $entry -or [string]$entry['status'] -ne 'pass') {
            $stage = $name
            if ($null -eq $entry) { $reason = 'missing' } else { $reason = [string]$entry['reason'] }
            break
        }
    }
    return [ordered]@{ status = $overall; stage = $stage; reason = $reason }
}

function Get-SlintAcceptanceExitCode {
    param([string]$DesktopStatus, [string]$ImeStatus, [bool]$CleanupOk)
    if (-not $CleanupOk) { return 7 }
    if ($DesktopStatus -eq 'fail') { return 5 }
    if ($DesktopStatus -eq 'pass' -and $ImeStatus -eq 'pass') { return 0 }
    return 20
}

# Dot-sourcing loads only the pure decision functions above; guest execution never runs in that mode.
if ($MyInvocation.InvocationName -eq '.') { return }

$script:ExitGuard = 2
$script:ExitInput = 3
$script:ExitDesktop = 5
$script:ExitCleanup = 7
$script:ExitIncomplete = 20

$sessionId = [int](Get-Process -Id $PID).SessionId
$apartmentState = [string][Threading.Thread]::CurrentThread.GetApartmentState()
if ($PSVersionTable.PSEdition -cne 'Desktop') {
    Write-Output 'FAIL guard: Windows PowerShell 5.1 (Desktop) required'
    exit $script:ExitGuard
}
if (-not (Test-SlintDesktopGuestGuard -GitHubActions $env:GITHUB_ACTIONS -RunnerEnvironment $env:RUNNER_ENVIRONMENT -RunnerOs $env:RUNNER_OS -RunnerTemp $env:RUNNER_TEMP -UserInteractive ([Environment]::UserInteractive) -SessionId $sessionId -ApartmentState $apartmentState)) {
    Write-Output 'FAIL guard: GitHub-hosted Windows interactive STA guest required'
    exit $script:ExitGuard
}
$runnerTempFull = [IO.Path]::GetFullPath($env:RUNNER_TEMP)
if (-not [IO.Directory]::Exists($runnerTempFull)) {
    Write-Output 'FAIL guard: RUNNER_TEMP is not an existing directory'
    exit $script:ExitGuard
}
if (([IO.File]::GetAttributes($runnerTempFull) -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
    Write-Output 'FAIL guard: RUNNER_TEMP is a reparse point'
    exit $script:ExitGuard
}

if ([string]::IsNullOrWhiteSpace($Exe) -or ($Exe.Replace([char]92, [char]47) -notmatch '^[A-Za-z]:/') -or -not [IO.File]::Exists($Exe)) {
    Write-Output 'FAIL input: -Exe must be an existing absolute file'
    exit $script:ExitInput
}
$exeFull = (Resolve-Path -LiteralPath $Exe).Path
if (([IO.File]::GetAttributes($exeFull) -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
    Write-Output 'FAIL input: -Exe must not be a reparse point'
    exit $script:ExitInput
}
if ([string]::IsNullOrWhiteSpace($OutDir) -or ($OutDir.Replace([char]92, [char]47) -notmatch '^[A-Za-z]:/')) {
    Write-Output 'FAIL input: -OutDir must be an absolute directory path'
    exit $script:ExitInput
}
$outFull = [IO.Path]::GetFullPath($OutDir)
if (-not (Test-SlintPathWithinBase -Path $outFull -Base $runnerTempFull)) {
    Write-Output 'FAIL input: -OutDir must be inside RUNNER_TEMP'
    exit $script:ExitInput
}
if ([IO.File]::Exists($outFull)) {
    Write-Output 'FAIL input: -OutDir is a file'
    exit $script:ExitInput
}
if (-not [IO.Directory]::Exists($outFull)) {
    [void][IO.Directory]::CreateDirectory($outFull)
}
if (([IO.File]::GetAttributes($outFull) -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
    Write-Output 'FAIL input: -OutDir must not be a reparse point'
    exit $script:ExitInput
}

$exeSha256 = (Get-FileHash -LiteralPath $exeFull -Algorithm SHA256).Hash.ToLowerInvariant()
$exeBytes = (Get-Item -LiteralPath $exeFull).Length
$exeName = [IO.Path]::GetFileName($exeFull)

$provision = [ordered]@{ requested = [bool]$ProvisionChineseIme; available = $false; languageAdded = $false; restartNeeded = $false; error = '' }
if ($ProvisionChineseIme) {
    $capability = 'Language.Basic~~~zh-CN~0.0.1.0'
    try {
        if ((Get-WindowsCapability -Online -Name $capability -ErrorAction Stop).State -ne 'Installed') {
            $install = Add-WindowsCapability -Online -Name $capability -ErrorAction Stop
            $provision['restartNeeded'] = [bool]$install.RestartNeeded
        }
        $provision['available'] = (Get-WindowsCapability -Online -Name $capability -ErrorAction Stop).State -eq 'Installed'
    } catch {
        $provision['error'] = 'capability-unavailable'
    }
    try {
        $languages = Get-WinUserLanguageList -ErrorAction Stop
        $tags = @($languages | ForEach-Object { [string]$_.LanguageTag })
        if ('zh-CN' -notin $tags) {
            [void]$languages.Add('zh-CN')
            Set-WinUserLanguageList $languages -Force -ErrorAction Stop
        }
        $tagsAfter = @((Get-WinUserLanguageList -ErrorAction Stop) | ForEach-Object { [string]$_.LanguageTag })
        $provision['languageAdded'] = ('zh-CN' -in $tagsAfter)
    } catch {
        if ($provision['error'] -eq '') { $provision['error'] = 'language-list-unavailable' }
    }
}

Add-Type -AssemblyName System.Drawing -ErrorAction Stop
$script:uiaAssemblies = $false
try {
    Add-Type -AssemblyName UIAutomationClient -ErrorAction Stop
    Add-Type -AssemblyName UIAutomationTypes -ErrorAction Stop
    $script:uiaAssemblies = $true
} catch {
    $script:uiaAssemblies = $false
}
if (-not ('SlintDesktopProbe' -as [type])) {
    Add-Type -Path (Join-Path $PSScriptRoot 'SlintDesktopProbe.cs') -ErrorAction Stop
}
[SlintDesktopProbe]::EnableDpiAwareness()

$script:uiaLive = $false
$script:deadlineUtc = [DateTime]::UtcNow.AddSeconds(150)
$script:owned = [System.Collections.Generic.List[Diagnostics.Process]]::new()
$script:sinkHwnd = [long]0
$script:profileRoot = $null
$script:profileRemoved = $false
$script:cleanupOk = $true
$script:fatalCategory = ''
$timer = [Diagnostics.Stopwatch]::StartNew()

$desktopItems = [ordered]@{
    launch = @{ status = 'fail'; reason = 'not-run' }
    screenshot = @{ status = 'fail'; reason = 'not-run' }
    controls = @{ status = 'unavailable'; reason = 'not-run' }
    closeAndReopen = @{ status = 'unavailable'; reason = 'not-run' }
    exitAndRelaunch = @{ status = 'unavailable'; reason = 'not-run' }
}
$desktopEvidence = [ordered]@{
    launchMs = -1
    windowTitle = ''
    windowVisible = $false
    foregroundAtLaunch = $false
    profileFilesPresent = $false
    launchScreenshot = ''
    launchScreenshotNonBlank = $false
    uiaTreeReady = $false
    editFocusAtLaunch = $false
    editTextAtLaunch = ''
    editChannelAtLaunch = 'none'
    buttonsAtLaunch = @()
    inventoryMatch = $false
    inventory = @()
    languageToggle = $null
    captureToggle = $null
    hideButton = $null
    hotkeyAfterHide = $false
    wmCloseHide = $false
    aliveAfterClose = $false
    hotkeyAfterClose = $false
    exitAndRelaunch = $null
}
$imeEvidence = [ordered]@{
    layoutCount = 0
    chineseLayoutCount = 0
    layoutAvailable = $false
    layoutActivated = $false
    chosenLangId = 0
    chosenHkl = ''
    imeControlOk = $false
    imeOpen = $false
    conversionMode = 0
    nativeMode = $false
    layoutRestored = $false
    uiaAvailable = $false
    focusObserved = $false
    defaultFocus = $false
    inputFocusReady = $false
    editFocusAtLaunch = $false
    focusAttemptedClick = $false
    compositionReadable = $false
    compositionLength = 0
    preeditVisualAvailable = $false
    preeditVisualChanged = 0
    preeditVisualRaw = 0
    preeditVisualTotal = 0
    preeditUiaChanged = $false
    preeditHan = 0
    preeditAsciiLetters = 0
    preeditText = ''
    preeditScreenshot = ''
    asciiDirectInput = $false
    candidateWindowVisible = $false
    candidateWindowKnown = $false
    candidateShotNonBlank = $false
    candidateScreenshot = ''
    candidateDetails = $null
    candidateUiaText = @()
    immCandidateReadable = $false
    immCandidateCount = 0
    candidateDismissed = $false
    commitUiaAvailable = $false
    commitText = ''
    commitHan = 0
    commitAsciiLetters = 0
    commitChanged = $false
    commitObserved = $false
    commitSelectionKey = '1'
    commitScreenshot = ''
    blurObserved = $false
    refocusForeground = $false
    refocusClickUsed = $false
    refocusPreedit = $false
    refocusPreeditIsolated = $false
    refocusCandidate = $false
    refocusHan = 0
    refocusAppended = $false
    refocusValueBefore = ''
    refocusValueAfter = ''
    refocusDetails = $null
}

function Set-ItemStatus {
    param([System.Collections.IDictionary]$Items, [string]$Name, [string]$Status, [string]$Reason)
    $Items[$Name] = @{ status = $Status; reason = $Reason }
}

function Wait-DesktopUntil {
    param([scriptblock]$Predicate, [int]$TimeoutMs)
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs -and [DateTime]::UtcNow -lt $script:deadlineUtc) {
        $ok = $false
        try { $ok = [bool](& $Predicate) } catch { $ok = $false }
        if ($ok) { return $true }
        Start-Sleep -Milliseconds 100
    }
    try { return [bool](& $Predicate) } catch { return $false }
}

function Save-ScreenImage {
    param([int]$X, [int]$Y, [int]$W, [int]$H, [string]$Path)
    if ($W -le 0 -or $H -le 0) { return $null }
    $bmp = $null
    $g = $null
    try {
        $bmp = [System.Drawing.Bitmap]::new($W, $H, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.CopyFromScreen($X, $Y, 0, 0, [System.Drawing.Size]::new($W, $H), [System.Drawing.CopyPixelOperation]::SourceCopy)
        $g.Dispose()
        $g = $null
        $rect = [System.Drawing.Rectangle]::new(0, 0, $W, $H)
        $data = $bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
        $stride = 0
        $bytes = $null
        try {
            $stride = $data.Stride
            $bytes = [Array]::CreateInstance([byte], $stride * $H)
            [Runtime.InteropServices.Marshal]::Copy($data.Scan0, $bytes, 0, $bytes.Length)
        } finally {
            $bmp.UnlockBits($data)
        }
        $bmp.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
        $nonUniform = [int][SlintDesktopProbe]::CountNonUniformPixels($bytes, $W, $H, $stride)
        $threshold = [Math]::Max(20, [int](($W * $H) / 2000))
        return [pscustomobject]@{
            File = [IO.Path]::GetFileName($Path)
            Width = $W
            Height = $H
            Stride = $stride
            Bytes = $bytes
            NonUniform = $nonUniform
            NonBlank = ($nonUniform -gt $threshold)
        }
    } catch {
        return $null
    } finally {
        if ($null -ne $g) { $g.Dispose() }
        if ($null -ne $bmp) { $bmp.Dispose() }
    }
}

function Save-WindowScreenshot {
    param([long]$Hwnd, [string]$Name)
    $info = [SlintDesktopProbe]::GetWindowInfo($Hwnd)
    if ($null -eq $info) { return $null }
    $w = [int]($info.Right - $info.Left)
    $h = [int]($info.Bottom - $info.Top)
    if ($w -le 0 -or $h -le 0) { return $null }
    return Save-ScreenImage -X ([int]$info.Left) -Y ([int]$info.Top) -W $w -H $h -Path (Join-Path $outFull $Name)
}

function Get-LineEditRegionImage {
    param([long]$Hwnd, $EditState, [string]$Name)
    if ($null -ne $EditState -and [bool]$EditState['ok'] -and $null -ne $EditState['bounds']) {
        $b = $EditState['bounds']
        if ([int]$b['w'] -gt 0 -and [int]$b['h'] -gt 0) {
            return Save-ScreenImage -X ([int]$b['x']) -Y ([int]$b['y']) -W ([int]$b['w']) -H ([int]$b['h']) -Path (Join-Path $outFull $Name)
        }
    }
    $info = [SlintDesktopProbe]::GetWindowInfo($Hwnd)
    if ($null -eq $info) { return $null }
    $w = [int]($info.Right - $info.Left)
    $h = [int]($info.Bottom - $info.Top)
    if ($w -le 0 -or $h -le 0) { return $null }
    return Save-ScreenImage -X ([int]$info.Left) -Y ([int]$info.Top) -W $w -H $h -Path (Join-Path $outFull $Name)
}

function Get-UiaRoot {
    param([long]$Hwnd)
    if (-not $script:uiaAssemblies) { return $null }
    try { return [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]$Hwnd) } catch { return $null }
}

function Get-UiaEditState {
    param($Root)
    $out = [ordered]@{ ok = $false; found = $false; text = ''; channel = 'none'; hasFocus = $false; enabled = $false; bounds = $null }
    if (-not $script:uiaAssemblies -or $null -eq $Root) { return $out }
    try {
        $AE = [System.Windows.Automation.AutomationElement]
        $cond = [System.Windows.Automation.PropertyCondition]::new($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::Edit)
        $edit = $Root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
        if ($null -eq $edit) { return $out }
        $out['found'] = $true
        try { $out['hasFocus'] = [bool]$edit.Current.HasKeyboardFocus } catch { }
        try { $out['enabled'] = [bool]$edit.Current.IsEnabled } catch { }
        try {
            $r = $edit.Current.BoundingRectangle
            if (-not $r.IsEmpty -and $r.Width -gt 0 -and $r.Height -gt 0) {
                $out['bounds'] = @{
                    x = [int][Math]::Round($r.X)
                    y = [int][Math]::Round($r.Y)
                    w = [int][Math]::Round($r.Width)
                    h = [int][Math]::Round($r.Height)
                }
            }
        } catch { }
        $vp = $null
        try {
            if ($edit.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$vp)) {
                $out['text'] = [string]$vp.Current.Value
                $out['channel'] = 'valuePattern'
                $out['ok'] = $true
            }
        } catch { }
        if (-not $out['ok']) {
            $tp = $null
            try {
                if ($edit.TryGetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern, [ref]$tp)) {
                    $out['text'] = [string]$tp.DocumentRange.GetText(-1)
                    $out['channel'] = 'textPattern'
                    $out['ok'] = $true
                }
            } catch { }
        }
    } catch { }
    return $out
}

function Get-UiaSnapshot {
    param($Root)
    $snap = [ordered]@{ ok = $false; buttons = @(); texts = @(); editFound = $false; editFocus = $false; editText = ''; editChannel = 'none'; editOk = $false }
    if (-not $script:uiaAssemblies -or $null -eq $Root) { return $snap }
    try {
        $AE = [System.Windows.Automation.AutomationElement]
        $buttons = @()
        $btnCond = [System.Windows.Automation.PropertyCondition]::new($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)
        $btnEls = $Root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $btnCond)
        $btnLimit = [Math]::Min($btnEls.Count, 40)
        for ($i = 0; $i -lt $btnLimit; $i++) {
            $el = $btnEls[$i]
            try {
                $name = [string]$el.Current.Name
                $enabled = [bool]$el.Current.IsEnabled
                $bounds = $null
                $r = $el.Current.BoundingRectangle
                if (-not $r.IsEmpty -and $r.Width -gt 0 -and $r.Height -gt 0) {
                    $bounds = @{
                        x = [int][Math]::Round($r.X)
                        y = [int][Math]::Round($r.Y)
                        w = [int][Math]::Round($r.Width)
                        h = [int][Math]::Round($r.Height)
                    }
                }
                $buttons += [pscustomobject]@{ Name = $name; Enabled = $enabled; Bounds = $bounds }
            } catch { }
        }
        $texts = @()
        $textCond = [System.Windows.Automation.PropertyCondition]::new($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::Text)
        $textEls = $Root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $textCond)
        $textLimit = [Math]::Min($textEls.Count, 40)
        for ($i = 0; $i -lt $textLimit; $i++) {
            try {
                $n = [string]$textEls[$i].Current.Name
                if (-not [string]::IsNullOrWhiteSpace($n)) { $texts += $n }
            } catch { }
        }
        $edit = Get-UiaEditState $Root
        $snap['buttons'] = $buttons
        $snap['texts'] = $texts
        $snap['editFound'] = [bool]$edit['found']
        $snap['editFocus'] = [bool]$edit['hasFocus']
        $snap['editText'] = [string]$edit['text']
        $snap['editChannel'] = [string]$edit['channel']
        $snap['editOk'] = [bool]$edit['ok']
        $snap['ok'] = $true
    } catch {
        $snap['ok'] = $false
    }
    return $snap
}

function Get-UiaWindowTextNames {
    param([long]$Hwnd, [int]$MaxNames)
    $names = @()
    if (-not $script:uiaAssemblies) { return $names }
    try {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]$Hwnd)
        if ($null -eq $root) { return $names }
        $all = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
        $limit = [Math]::Min($all.Count, 40)
        for ($i = 0; $i -lt $limit; $i++) {
            try {
                $el = $all[$i]
                $ct = [string]$el.Current.ControlType.ProgrammaticName
                if ($ct -in @('ControlType.Text', 'ControlType.ListItem', 'ControlType.Button', 'ControlType.Edit')) {
                    $n = [string]$el.Current.Name
                    if (-not [string]::IsNullOrWhiteSpace($n)) {
                        $names += $n
                        if ($names.Count -ge $MaxNames) { break }
                    }
                }
            } catch { }
        }
    } catch { }
    return $names
}

function Get-FocusState {
    param([long]$Hwnd)
    $fg = [SlintDesktopProbe]::GetForegroundWindowHandle()
    $appPid = [SlintDesktopProbe]::GetWindowPid($Hwnd)
    $thread = [SlintDesktopProbe]::GetWindowThread($Hwnd)
    $focusHwnd = [long]0
    if ($thread -ne 0) { $focusHwnd = [long][SlintDesktopProbe]::GetGuiThreadFocus($thread) }
    $focusPid = 0
    if ($focusHwnd -ne 0) { $focusPid = [int][SlintDesktopProbe]::GetWindowPid($focusHwnd) }
    return [ordered]@{
        foreground = $fg
        appHwnd = $Hwnd
        foregroundMatches = ($fg -eq $Hwnd)
        focusHwnd = $focusHwnd
        focusPid = $focusPid
        appPid = $appPid
        focusMatches = ($focusHwnd -ne 0 -and $focusPid -eq $appPid)
    }
}

function Assert-AppForeground {
    param([long]$Hwnd, [int]$TimeoutMs)
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs -and [DateTime]::UtcNow -lt $script:deadlineUtc) {
        if ([SlintDesktopProbe]::GetForegroundWindowHandle() -eq $Hwnd) { return $true }
        [void][SlintDesktopProbe]::FocusWindow($Hwnd)
        Start-Sleep -Milliseconds 100
    }
    return ([SlintDesktopProbe]::GetForegroundWindowHandle() -eq $Hwnd)
}

function Test-KeyTargetReady {
    param([long]$Hwnd, [int]$LangId)
    $focus = Get-FocusState $Hwnd
    if (-not $focus['foregroundMatches'] -or -not $focus['focusMatches']) { return $false }
    $thread = [SlintDesktopProbe]::GetWindowThread($Hwnd)
    if ($thread -eq 0) { return $false }
    $hkl = [SlintDesktopProbe]::GetThreadKeyboardLayout($thread)
    if ([SlintDesktopProbe]::LayoutLangId($hkl) -ne $LangId) { return $false }
    if (-not [SlintDesktopProbe]::IsImeLayout($hkl)) { return $false }
    return $true
}

function Send-PinyinKeys {
    param([string]$Letters, [long]$Hwnd, [int]$LangId, [int]$GapMs)
    foreach ($ch in $Letters.ToCharArray()) {
        $code = [int][char]$ch
        if ($code -lt 97 -or $code -gt 122) { return $false }
        if (-not (Test-KeyTargetReady -Hwnd $Hwnd -LangId $LangId)) { return $false }
        if (-not [SlintDesktopProbe]::SendScanKey([uint16]($code - 32))) { return $false }
        Start-Sleep -Milliseconds $GapMs
    }
    return $true
}

function Get-VisibleWindowsSnapshot {
    param([int]$OwnPid, [int]$AppPid)
    $list = @()
    foreach ($w in [SlintDesktopProbe]::GetTopLevelWindows()) {
        if (-not $w.Visible) { continue }
        if ($w.Pid -eq $OwnPid -or $w.Pid -eq $AppPid) { continue }
        $width = [int]($w.Right - $w.Left)
        $height = [int]($w.Bottom - $w.Top)
        if ($width -le 0 -or $height -le 0) { continue }
        $list += [pscustomobject]@{
            Hwnd = [long]$w.Hwnd
            Pid = [int]$w.Pid
            Title = [string]$w.Title
            ClassName = [string]$w.ClassName
            ProcessName = [string]$w.ProcessName
            Left = [int]$w.Left
            Top = [int]$w.Top
            Width = $width
            Height = $height
        }
    }
    return $list
}

function Get-NewImeWindows {
    param([object[]]$Before, [object[]]$After)
    $seen = @{}
    if ($null -ne $Before) {
        foreach ($item in $Before) {
            if ($null -ne $item) { $seen[[long]$item.Hwnd] = $true }
        }
    }
    $result = @()
    if ($null -ne $After) {
        foreach ($item in $After) {
            if ($null -ne $item -and -not $seen.ContainsKey([long]$item.Hwnd)) { $result += $item }
        }
    }
    return $result
}

function Invoke-UiaButtonClick {
    param([long]$Hwnd, [string]$Name)
    if (-not $script:uiaAssemblies) { return [ordered]@{ ok = $false; reason = 'uia-unavailable' } }
    $root = Get-UiaRoot $Hwnd
    $snap = Get-UiaSnapshot $root
    if (-not $snap['ok']) { return [ordered]@{ ok = $false; reason = 'uia-snapshot-failed' } }
    $found = @()
    foreach ($b in @($snap['buttons'])) {
        if ([string]$b.Name -ceq $Name) { $found += $b }
    }
    if ($found.Count -ne 1) { return [ordered]@{ ok = $false; reason = 'button-not-unique' } }
    $button = $found[0]
    if (-not $button.Enabled) { return [ordered]@{ ok = $false; reason = 'button-disabled' } }
    if ($null -eq $button.Bounds) { return [ordered]@{ ok = $false; reason = 'button-bounds-unavailable' } }
    if (-not (Assert-AppForeground -Hwnd $Hwnd -TimeoutMs 2500)) { return [ordered]@{ ok = $false; reason = 'foreground-not-acquired' } }
    $x = [int]$button.Bounds.x + [int]($button.Bounds.w / 2)
    $y = [int]$button.Bounds.y + [int]($button.Bounds.h / 2)
    [SlintDesktopProbe]::PumpMessages()
    if (-not [SlintDesktopProbe]::SendMouseClick($x, $y)) { return [ordered]@{ ok = $false; reason = 'click-input-failed' } }
    return [ordered]@{ ok = $true; x = $x; y = $y; name = $Name }
}

function Start-DesktopApp {
    param([string]$ExePath, [string]$LocalAppData, [string]$WorkDir)
    $psi = [Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $ExePath
    $psi.Arguments = '--desktop'
    $psi.UseShellExecute = $false
    $psi.WorkingDirectory = $WorkDir
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    $psi.EnvironmentVariables['LOCALAPPDATA'] = $LocalAppData
    $process = [Diagnostics.Process]::Start($psi)
    $process | Add-Member -NotePropertyName OutTask -NotePropertyValue $process.StandardOutput.ReadToEndAsync()
    $process | Add-Member -NotePropertyName ErrTask -NotePropertyValue $process.StandardError.ReadToEndAsync()
    $script:owned.Add($process)
    return $process
}

function Wait-DesktopWindow {
    param([Diagnostics.Process]$Process, [int]$TimeoutMs)
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs -and [DateTime]::UtcNow -lt $script:deadlineUtc) {
        if ($Process.HasExited) { return $null }
        $win = [SlintDesktopProbe]::FindVisibleWindow([int]$Process.Id, 'Paste3000')
        if ($null -ne $win) { return $win }
        Start-Sleep -Milliseconds 100
    }
    return $null
}

function Read-ProfileLanguage {
    param([string]$LocalAppData)
    $path = Join-Path $LocalAppData 'Paste3000-Native\settings.json'
    if (-not [IO.File]::Exists($path)) { return '' }
    try {
        $json = [IO.File]::ReadAllText($path) | ConvertFrom-Json
        if ($null -ne $json.appearance -and $null -ne $json.appearance.language) { return [string]$json.appearance.language }
    } catch { }
    return ''
}

function Invoke-ImeAttempt {
    param(
        [long]$Hwnd,
        [int]$LangId,
        [string]$Letters,
        [string]$Prefix,
        [string]$BaselineText,
        [int]$PreviousHan,
        [object]$BaselineImage,
        [object[]]$BaselineWindows,
        [ValidateSet(1, 2)][int]$Choice = 1
    )
    if ($null -eq $BaselineWindows) { $BaselineWindows = @() }
    $res = [ordered]@{
        keyTargetReady = $false
        typed = $false
        compositionReadable = $false
        compositionLength = 0
        preeditVisualAvailable = $false
        preeditVisualChanged = 0
        preeditVisualRaw = 0
        preeditVisualTotal = 0
        preeditUiaChanged = $false
        preeditHan = 0
        preeditAsciiLetters = 0
        preeditText = ''
        preeditIsolated = $false
        preeditObserved = $false
        preeditScreenshot = ''
        asciiDirectInput = $false
        candidateWindowVisible = $false
        candidateWindowKnown = $false
        candidateShotNonBlank = $false
        candidateScreenshot = ''
        candidateDetails = $null
        candidateUiaText = @()
        immCandidateReadable = $false
        immCandidateCount = 0
        candidateDismissed = $false
        commitUiaAvailable = $false
        commitText = ''
        commitHan = 0
        commitAsciiLetters = 0
        commitChanged = $false
        commitObserved = $false
        commitSelectionKey = '1'
        commitScreenshot = ''
        commitVisualChanged = 0
    }
    if (-not (Test-KeyTargetReady -Hwnd $Hwnd -LangId $LangId)) { return $res }
    $res['keyTargetReady'] = $true
    if (-not (Send-PinyinKeys -Letters $Letters -Hwnd $Hwnd -LangId $LangId -GapMs 70)) { return $res }
    $res['typed'] = $true

    $appPid = [SlintDesktopProbe]::GetWindowPid($Hwnd)
    $during = Get-UiaEditState (Get-UiaRoot $Hwnd)
    $preeditSeen = $false
    $compText = ''
    $compLen = 0
    $preeditDeadline = [DateTime]::UtcNow.AddMilliseconds(4500)
    while ([DateTime]::UtcNow -lt $preeditDeadline -and [DateTime]::UtcNow -lt $script:deadlineUtc) {
        $compOk = [SlintDesktopProbe]::TryGetImeComposition($Hwnd, [ref]$compText, [ref]$compLen)
        if ($compOk) {
            $res['compositionReadable'] = $true
            $res['compositionLength'] = [Math]::Max(0, [int]$compLen)
        }
        $nowWindows = @(Get-VisibleWindowsSnapshot -OwnPid $PID -AppPid $appPid)
        $newWins = @(Get-NewImeWindows -Before $BaselineWindows -After $nowWindows)
        $during = Get-UiaEditState (Get-UiaRoot $Hwnd)
        $uiaChanged = ($during['ok'] -and ([string]$during['text'] -cne $BaselineText))
        if (([int]$res['compositionLength'] -gt 0) -or $uiaChanged -or ($newWins.Count -gt 0)) {
            $preeditSeen = $true
            break
        }
        Start-Sleep -Milliseconds 120
    }
    Start-Sleep -Milliseconds 320

    $compText = ''
    $compLen = 0
    $compOk = [SlintDesktopProbe]::TryGetImeComposition($Hwnd, [ref]$compText, [ref]$compLen)
    if ($compOk) {
        $res['compositionReadable'] = $true
        $res['compositionLength'] = [Math]::Max(0, [int]$compLen)
    }
    $during = Get-UiaEditState (Get-UiaRoot $Hwnd)
    if ($during['ok']) {
        $duringText = [string]$during['text']
        $res['preeditText'] = $duringText
        $res['preeditUiaChanged'] = ($duringText -cne $BaselineText)
        $duringEv = Get-SlintTextEvidence $duringText
        $res['preeditHan'] = [int]$duringEv['han']
        $res['preeditAsciiLetters'] = [int]$duringEv['asciiLetters']
    }
    $preeditShot = Get-LineEditRegionImage -Hwnd $Hwnd -EditState $during -Name ($Prefix + '-preedit.png')
    if ($null -ne $preeditShot) {
        $res['preeditVisualAvailable'] = $true
        $res['preeditScreenshot'] = [string]$preeditShot.File
        if ($null -ne $BaselineImage -and [int]$BaselineImage.Width -eq [int]$preeditShot.Width -and [int]$BaselineImage.Height -eq [int]$preeditShot.Height) {
            $raw = [int][SlintDesktopProbe]::CountChangedPixels($BaselineImage.Bytes, $preeditShot.Bytes, [int]$preeditShot.Width, [int]$preeditShot.Height, [int]$BaselineImage.Stride, [int]$preeditShot.Stride, 30)
            $res['preeditVisualRaw'] = $raw
            $res['preeditVisualTotal'] = [int]($preeditShot.Width * $preeditShot.Height)
            $visualThreshold = [Math]::Max(60, [int](($preeditShot.Width * $preeditShot.Height) * 0.002))
            if ($raw -gt $visualThreshold) { $res['preeditVisualChanged'] = $raw }
        }
    }

    $nowWindows = @(Get-VisibleWindowsSnapshot -OwnPid $PID -AppPid $appPid)
    $newWins = @(Get-NewImeWindows -Before $BaselineWindows -After $nowWindows)
    if ($newWins.Count -eq 0 -and ([int]$res['compositionLength'] -gt 0 -or [bool]$res['preeditUiaChanged'])) {
        $candDeadline = [DateTime]::UtcNow.AddMilliseconds(2000)
        while ([DateTime]::UtcNow -lt $candDeadline -and [DateTime]::UtcNow -lt $script:deadlineUtc) {
            Start-Sleep -Milliseconds 150
            $nowWindows = @(Get-VisibleWindowsSnapshot -OwnPid $PID -AppPid $appPid)
            $newWins = @(Get-NewImeWindows -Before $BaselineWindows -After $nowWindows)
            if ($newWins.Count -gt 0) { break }
        }
    }
    $chosenWin = $null
    foreach ($w in $newWins) {
        $known = Test-SlintKnownImeWindow -ProcessName ([string]$w.ProcessName) -ClassName ([string]$w.ClassName) -Title ([string]$w.Title)
        $area = [int]($w.Width * $w.Height)
        $take = $false
        if ($null -eq $chosenWin) { $take = $true }
        elseif ($known -and -not $chosenWin['known']) { $take = $true }
        elseif ($known -eq $chosenWin['known'] -and $area -gt $chosenWin['area']) { $take = $true }
        if ($take) { $chosenWin = @{ window = $w; known = [bool]$known; area = $area } }
    }
    if ($null -ne $chosenWin) {
        $cw = $chosenWin['window']
        $res['candidateWindowVisible'] = $true
        $res['candidateWindowKnown'] = [bool]$chosenWin['known']
        $candShot = Save-ScreenImage -X ([int]$cw.Left) -Y ([int]$cw.Top) -W ([int]$cw.Width) -H ([int]$cw.Height) -Path (Join-Path $outFull ($Prefix + '-candidate.png'))
        if ($null -ne $candShot) {
            $res['candidateScreenshot'] = [string]$candShot.File
            $res['candidateShotNonBlank'] = [bool]$candShot.NonBlank
        }
        $res['candidateDetails'] = [ordered]@{
            processName = [string]$cw.ProcessName
            className = [string]$cw.ClassName
            title = [string]$cw.Title
            width = [int]$cw.Width
            height = [int]$cw.Height
            knownImeWindow = [bool]$chosenWin['known']
            windowCount = $newWins.Count
        }
        $res['candidateUiaText'] = @(Get-UiaWindowTextNames -Hwnd ([long]$cw.Hwnd) -MaxNames 12)
    }
    $immCount = 0
    $immNonAscii = 0
    $immOk = [SlintDesktopProbe]::TryGetImeCandidates($Hwnd, [ref]$immCount, [ref]$immNonAscii)
    if ($immOk) {
        $res['immCandidateReadable'] = $true
        $res['immCandidateCount'] = [Math]::Max(0, [int]$immCount)
    }

    $lineEditSignal = ([int]$res['preeditVisualChanged'] -gt 0) -or [bool]$res['preeditUiaChanged']
    $imeSignal = ([int]$res['compositionLength'] -gt 0) -or [bool]$res['candidateWindowVisible'] -or [bool]$res['preeditUiaChanged']
    $asciiDuring = 0
    if ($during['ok']) { $asciiDuring = [int](Get-SlintTextEvidence ([string]$during['text']))['asciiLetters'] }
    $baseAscii = [int](Get-SlintTextEvidence $BaselineText)['asciiLetters']
    [void](Save-WindowScreenshot -Hwnd $Hwnd -Name ($Prefix + '-composition.png'))
    $segmented = Test-SegmentedPinyin ([string]$res['preeditText']) $Letters $BaselineText
    $res['asciiDirectInput'] = ((-not $segmented) -and ([int]$res['compositionLength'] -eq 0) -and ($newWins.Count -eq 0) -and [bool]$during['ok'] -and ($asciiDuring -ge ($baseAscii + $Letters.Length)) -and ([int]$res['preeditHan'] -le $PreviousHan))
    $res['preeditIsolated'] = ([int]$res['preeditHan'] -le $PreviousHan)
    $res['preeditObserved'] = ((-not [bool]$res['asciiDirectInput']) -and $lineEditSignal -and $imeSignal -and [bool]$res['preeditIsolated'])

    $shouldCommit = [bool]$res['typed'] -and (-not [bool]$res['asciiDirectInput']) -and ([bool]$res['preeditObserved'] -or $preeditSeen -or [bool]$res['candidateWindowVisible'])
    if ($shouldCommit) {
        if (Test-KeyTargetReady -Hwnd $Hwnd -LangId $LangId) {
            if ([SlintDesktopProbe]::SendScanKey([uint16](0x30 + $Choice))) {
                $res['commitSelectionKey'] = [string]$Choice
                $commitDeadline = [DateTime]::UtcNow.AddMilliseconds(6000)
                $after = $null
                while ([DateTime]::UtcNow -lt $commitDeadline -and [DateTime]::UtcNow -lt $script:deadlineUtc) {
                    Start-Sleep -Milliseconds 150
                    $after = Get-UiaEditState (Get-UiaRoot $Hwnd)
                    if ($after['ok']) {
                        $afterEv = Get-SlintTextEvidence ([string]$after['text'])
                        if ([int]$afterEv['han'] -gt $PreviousHan) { break }
                    } elseif (-not $script:uiaLive) {
                        break
                    }
                }
                Start-Sleep -Milliseconds 350
                $after = Get-UiaEditState (Get-UiaRoot $Hwnd)
                if ($after['ok']) {
                    $afterText = [string]$after['text']
                    $res['commitUiaAvailable'] = $true
                    $res['commitText'] = $afterText
                    $afterEv = Get-SlintTextEvidence $afterText
                    $res['commitHan'] = [int]$afterEv['han']
                    $res['commitAsciiLetters'] = [int]$afterEv['asciiLetters']
                    $res['commitChanged'] = ($afterText -cne [string]$during['text'])
                    $res['commitObserved'] = ([int]$res['commitHan'] -gt $PreviousHan)
                }
                Start-Sleep -Milliseconds 250
                $afterWindows = @(Get-VisibleWindowsSnapshot -OwnPid $PID -AppPid $appPid)
                $still = @()
                if ($null -ne $chosenWin) {
                    $candHwnd = [long]$chosenWin['window'].Hwnd
                    foreach ($w in $afterWindows) { if ([long]$w.Hwnd -eq $candHwnd) { $still += $w } }
                }
                $res['candidateDismissed'] = ($null -ne $chosenWin -and $still.Count -eq 0)
                $commitShot = Get-LineEditRegionImage -Hwnd $Hwnd -EditState $after -Name ($Prefix + '-commit.png')
                if ($null -ne $commitShot) {
                    $res['commitScreenshot'] = [string]$commitShot.File
                    if ($null -ne $preeditShot -and [int]$preeditShot.Width -eq [int]$commitShot.Width -and [int]$preeditShot.Height -eq [int]$commitShot.Height) {
                        $res['commitVisualChanged'] = [int][SlintDesktopProbe]::CountChangedPixels($preeditShot.Bytes, $commitShot.Bytes, [int]$commitShot.Width, [int]$commitShot.Height, [int]$preeditShot.Stride, [int]$commitShot.Stride, 30)
                    }
                }
            }
        }
    }
    return $res
}

function Merge-ImeAttempt {
    param([System.Collections.IDictionary]$Target, [System.Collections.IDictionary]$Attempt)
    foreach ($key in @('compositionReadable', 'compositionLength', 'preeditVisualAvailable', 'preeditVisualChanged', 'preeditVisualRaw', 'preeditVisualTotal', 'preeditUiaChanged', 'preeditHan', 'preeditAsciiLetters', 'preeditText', 'preeditScreenshot', 'asciiDirectInput', 'candidateWindowVisible', 'candidateWindowKnown', 'candidateShotNonBlank', 'candidateScreenshot', 'candidateDetails', 'candidateUiaText', 'immCandidateReadable', 'immCandidateCount', 'candidateDismissed', 'commitUiaAvailable', 'commitText', 'commitHan', 'commitAsciiLetters', 'commitChanged', 'commitObserved', 'commitSelectionKey', 'commitScreenshot')) {
        $Target[$key] = $Attempt[$key]
    }
}

$localAppData = $null
$app = $null
$appHwnd = [long]0
$profileDir = $null

try {
    $profileRootName = 'slint-desktop-profile-' + [guid]::NewGuid().ToString('N')
    $script:profileRoot = Join-Path $runnerTempFull $profileRootName
    $localAppData = Join-Path $script:profileRoot 'LocalAppData'
    [void][IO.Directory]::CreateDirectory($localAppData)
    $profileDir = Join-Path $localAppData 'Paste3000-Native'

    $launchStart = [Diagnostics.Stopwatch]::StartNew()
    $app = Start-DesktopApp -ExePath $exeFull -LocalAppData $localAppData -WorkDir $script:profileRoot
    $win = Wait-DesktopWindow -Process $app -TimeoutMs 30000
    if ($null -eq $win) {
        $launchReason = 'window-not-found'
        if ($app.HasExited) { $launchReason = 'process-exited' }
        Set-ItemStatus $desktopItems 'launch' 'fail' $launchReason
        throw ('LAUNCH:' + $launchReason)
    }
    $desktopEvidence['launchMs'] = [int]$launchStart.ElapsedMilliseconds
    $appHwnd = [long]$win.Hwnd
    $desktopEvidence['windowTitle'] = [string]$win.Title
    $desktopEvidence['windowVisible'] = [bool]$win.Visible
    $fgOk = Assert-AppForeground -Hwnd $appHwnd -TimeoutMs 4000
    $desktopEvidence['foregroundAtLaunch'] = [bool]$fgOk
    $profileFilesOk = Wait-DesktopUntil -Predicate {
        [IO.File]::Exists((Join-Path $profileDir 'settings.json')) -and [IO.File]::Exists((Join-Path $profileDir 'history.sqlite3'))
    } -TimeoutMs 6000
    $desktopEvidence['profileFilesPresent'] = [bool]$profileFilesOk
    if (([string]$win.Title -ceq 'Paste3000') -and [bool]$win.Visible -and [bool]$profileFilesOk) {
        Set-ItemStatus $desktopItems 'launch' 'pass' 'window-ready'
    } else {
        $launchReason = 'window-state-mismatch'
        if (-not [bool]$profileFilesOk) { $launchReason = 'profile-files-missing' }
        elseif ([string]$win.Title -cne 'Paste3000') { $launchReason = 'title-mismatch' }
        Set-ItemStatus $desktopItems 'launch' 'fail' $launchReason
        throw ('LAUNCH:' + $launchReason)
    }

    $launchShot = Save-WindowScreenshot -Hwnd $appHwnd -Name 'desktop-launch.png'
    if ($null -ne $launchShot -and [bool]$launchShot.NonBlank) {
        $desktopEvidence['launchScreenshot'] = [string]$launchShot.File
        $desktopEvidence['launchScreenshotNonBlank'] = $true
        Set-ItemStatus $desktopItems 'screenshot' 'pass' 'window-captured'
    } else {
        if ($null -ne $launchShot) { $desktopEvidence['launchScreenshot'] = [string]$launchShot.File }
        $shotReason = 'capture-failed'
        if ($null -ne $launchShot) { $shotReason = 'capture-blank' }
        Set-ItemStatus $desktopItems 'screenshot' 'fail' $shotReason
    }

    $uiaReady = $false
    $snapshotAtLaunch = $null
    if ($script:uiaAssemblies) {
        $uiaReady = Wait-DesktopUntil -Predicate {
            $root = Get-UiaRoot $appHwnd
            if ($null -eq $root) { return $false }
            $snap = Get-UiaSnapshot $root
            return ([bool]$snap['ok'] -and [bool]$snap['editFound'] -and @($snap['buttons']).Count -ge 4)
        } -TimeoutMs 8000
        if ($uiaReady) { $snapshotAtLaunch = Get-UiaSnapshot (Get-UiaRoot $appHwnd) }
    }
    $script:uiaLive = $uiaReady
    $desktopEvidence['uiaTreeReady'] = [bool]$uiaReady
    $imeEvidence['uiaAvailable'] = [bool]$uiaReady

    $editFocusAtLaunch = $false
    if ($uiaReady -and $null -ne $snapshotAtLaunch) {
        $editFocusAtLaunch = [bool]$snapshotAtLaunch['editFocus']
        $desktopEvidence['editFocusAtLaunch'] = $editFocusAtLaunch
        $desktopEvidence['editTextAtLaunch'] = [string]$snapshotAtLaunch['editText']
        $desktopEvidence['editChannelAtLaunch'] = [string]$snapshotAtLaunch['editChannel']
        $buttonsAtLaunch = @()
        foreach ($b in @($snapshotAtLaunch['buttons'])) {
            $buttonsAtLaunch += [ordered]@{ name = [string]$b.Name; enabled = [bool]$b.Enabled }
        }
        $desktopEvidence['buttonsAtLaunch'] = $buttonsAtLaunch
        $expectedButtons = @(
            @{ name = 'EN'; enabled = $true },
            @{ name = '开启记录'; enabled = $true },
            @{ name = '上一页'; enabled = $false },
            @{ name = '下一页'; enabled = $false },
            @{ name = '复制'; enabled = $false },
            @{ name = '粘贴到原窗口'; enabled = $false },
            @{ name = '隐藏'; enabled = $true },
            @{ name = '退出'; enabled = $true }
        )
        $inventory = @()
        $allMatch = $true
        foreach ($exp in $expectedButtons) {
            $matchesFound = @($snapshotAtLaunch['buttons'] | Where-Object { [string]$_.Name -ceq [string]$exp.name })
            $present = ($matchesFound.Count -eq 1)
            $enabledMatch = $false
            if ($present) { $enabledMatch = ([bool]$matchesFound[0].Enabled -eq [bool]$exp.enabled) }
            $itemMatch = ($present -and $enabledMatch)
            if (-not $itemMatch) { $allMatch = $false }
            $inventory += [ordered]@{ name = [string]$exp.name; expectedEnabled = [bool]$exp.enabled; present = $present; enabledMatch = $enabledMatch; match = $itemMatch }
        }
        $desktopEvidence['inventory'] = $inventory
        $desktopEvidence['inventoryMatch'] = $allMatch
    }
    $imeEvidence['editFocusAtLaunch'] = $editFocusAtLaunch

    # IME evidence collection on the real Slint LineEdit.
    $appThread = [SlintDesktopProbe]::GetWindowThread($appHwnd)
    $originalThreadHkl = [long]0
    if ($appThread -ne 0) { $originalThreadHkl = [long][SlintDesktopProbe]::GetThreadKeyboardLayout($appThread) }
    $layoutModels = @()
    foreach ($h in [SlintDesktopProbe]::GetKeyboardLayouts()) {
        $hklValue = [long]$h
        $layoutModels += @{
            Hkl = $hklValue
            LangId = [int][SlintDesktopProbe]::LayoutLangId($hklValue)
            IsIme = [bool][SlintDesktopProbe]::IsImeLayout($hklValue)
        }
    }
    $imeEvidence['layoutCount'] = $layoutModels.Count
    $chineseLayouts = @()
    foreach ($lm in $layoutModels) {
        if ([bool]$lm['IsIme'] -and ([int]$lm['LangId'] -in @(0x0804, 0x0404, 0x0c04, 0x1004, 0x1404))) { $chineseLayouts += $lm }
    }
    $imeEvidence['chineseLayoutCount'] = $chineseLayouts.Count
    $chosenLayout = Select-SlintChineseImeLayout -Layouts $layoutModels
    if ($null -ne $chosenLayout) {
        $imeEvidence['layoutAvailable'] = $true
        $imeEvidence['chosenLangId'] = [int]$chosenLayout['LangId']
        $imeEvidence['chosenHkl'] = ('0x{0:X8}' -f [long]$chosenLayout['Hkl'])
        [void][SlintDesktopProbe]::RequestInputLanguage($appHwnd, [long]$chosenLayout['Hkl'])
        $activated = Wait-DesktopUntil -Predicate {
            $hkl = [SlintDesktopProbe]::GetThreadKeyboardLayout($appThread)
            return ([SlintDesktopProbe]::LayoutLangId($hkl) -eq [int]$chosenLayout['LangId'] -and [SlintDesktopProbe]::IsImeLayout($hkl))
        } -TimeoutMs 6000
        if (-not $activated) {
            [void][SlintDesktopProbe]::RequestInputLanguage($appHwnd, [long]$chosenLayout['Hkl'])
            $activated = Wait-DesktopUntil -Predicate {
                $hkl = [SlintDesktopProbe]::GetThreadKeyboardLayout($appThread)
                return ([SlintDesktopProbe]::LayoutLangId($hkl) -eq [int]$chosenLayout['LangId'] -and [SlintDesktopProbe]::IsImeLayout($hkl))
            } -TimeoutMs 3000
        }
        $imeEvidence['layoutActivated'] = [bool]$activated
        if ($activated) {
            $openOk = $false
            $openBefore = [SlintDesktopProbe]::ImeControl($appHwnd, 0x0005, 0, [ref]$openOk)
            $setOpenOk = $false
            [void][SlintDesktopProbe]::ImeControl($appHwnd, 0x0006, 1, [ref]$setOpenOk)
            $convOk = $false
            $conv = [SlintDesktopProbe]::ImeControl($appHwnd, 0x0001, 0, [ref]$convOk)
            $setConvOk = $false
            [void][SlintDesktopProbe]::ImeControl($appHwnd, 0x0002, ([int]$conv -bor 0x0001), [ref]$setConvOk)
            $readOpenOk = $false
            $readOpen = [SlintDesktopProbe]::ImeControl($appHwnd, 0x0005, 0, [ref]$readOpenOk)
            $readConvOk = $false
            $readConv = [SlintDesktopProbe]::ImeControl($appHwnd, 0x0001, 0, [ref]$readConvOk)
            $imeEvidence['imeControlOk'] = ($readOpenOk -and $readConvOk)
            $imeEvidence['imeOpen'] = ($readOpenOk -and [int]$readOpen -ne 0)
            if ($readConvOk) { $imeEvidence['conversionMode'] = [int]$readConv }
            $imeEvidence['nativeMode'] = ($readConvOk -and (([int]$readConv -band 0x0001) -ne 0))
            if (-not [bool]$imeEvidence['nativeMode']) {
                [void][SlintDesktopProbe]::SendScanKey([uint16]0x10)
                Start-Sleep -Milliseconds 250
                $retryOk = $false
                $retryConv = [SlintDesktopProbe]::ImeControl($appHwnd, 0x0001, 0, [ref]$retryOk)
                if ($retryOk) {
                    $imeEvidence['conversionMode'] = [int]$retryConv
                    $imeEvidence['nativeMode'] = (([int]$retryConv -band 0x0001) -ne 0)
                }
            }
        }
    }

    $fgReady = Assert-AppForeground -Hwnd $appHwnd -TimeoutMs 4000
    $focusAtStart = Get-FocusState $appHwnd
    $imeEvidence['inputFocusReady'] = ([bool]$fgReady -and [bool]$focusAtStart['focusMatches'])
    $imeEvidence['focusObserved'] = ([bool]$uiaReady -and $null -ne $snapshotAtLaunch -and [bool]$snapshotAtLaunch['editFound'])

    if ([bool]$imeEvidence['layoutActivated'] -and [bool]$imeEvidence['inputFocusReady']) {
        $editBefore = Get-UiaEditState (Get-UiaRoot $appHwnd)
        $baselineText = ''
        if ($editBefore['ok']) { $baselineText = [string]$editBefore['text'] }
        $baselineImage = Get-LineEditRegionImage -Hwnd $appHwnd -EditState $editBefore -Name 'ime-lineedit-baseline.png'
        $baselineWindows = @(Get-VisibleWindowsSnapshot -OwnPid $PID -AppPid ([int]$app.Id))
        $attempt1 = Invoke-ImeAttempt -Hwnd $appHwnd -LangId ([int]$chosenLayout['LangId']) -Letters 'nihao' -Prefix 'ime-default' -BaselineText $baselineText -PreviousHan 0 -BaselineImage $baselineImage -BaselineWindows $baselineWindows
        $primary = $attempt1
        $usedClickRetry = $false
        if (-not [bool]$attempt1['preeditObserved'] -and -not [bool]$attempt1['asciiDirectInput']) {
            # Cancel any partial composition before retrying with an explicit LineEdit click.
            if ([int]$attempt1['compositionLength'] -gt 0 -or [bool]$attempt1['candidateWindowVisible']) {
                if (Test-KeyTargetReady -Hwnd $appHwnd -LangId ([int]$chosenLayout['LangId'])) { [void][SlintDesktopProbe]::SendScanKey([uint16]0x1B) }
                Start-Sleep -Milliseconds 300
            }
            if ($null -ne $editBefore['bounds'] -and (Assert-AppForeground -Hwnd $appHwnd -TimeoutMs 2000)) {
                $b = $editBefore['bounds']
                $clickX = [int]$b['x'] + [int]($b['w'] / 2)
                $clickY = [int]$b['y'] + [int]($b['h'] / 2)
                $imeEvidence['focusAttemptedClick'] = [bool][SlintDesktopProbe]::SendMouseClick($clickX, $clickY)
                Start-Sleep -Milliseconds 300
                $clickedEdit = Get-UiaEditState (Get-UiaRoot $appHwnd)
                $baselineText2 = ''
                if ($clickedEdit['ok']) { $baselineText2 = [string]$clickedEdit['text'] }
                $baselineImage2 = Get-LineEditRegionImage -Hwnd $appHwnd -EditState $clickedEdit -Name 'ime-clicked-baseline.png'
                $baselineWindows2 = @(Get-VisibleWindowsSnapshot -OwnPid $PID -AppPid ([int]$app.Id))
                if (Assert-AppForeground -Hwnd $appHwnd -TimeoutMs 2000) {
                    $attempt2 = Invoke-ImeAttempt -Hwnd $appHwnd -LangId ([int]$chosenLayout['LangId']) -Letters 'nihao' -Prefix 'ime-clicked' -BaselineText $baselineText2 -PreviousHan 0 -BaselineImage $baselineImage2 -BaselineWindows $baselineWindows2
                    if ([bool]$attempt2['typed']) {
                        $primary = $attempt2
                        $usedClickRetry = $true
                    }
                }
            }
        }
        Merge-ImeAttempt -Target $imeEvidence -Attempt $primary
        if ($usedClickRetry) { $imeEvidence['defaultFocus'] = $false }
        else { $imeEvidence['defaultFocus'] = ([bool]$editFocusAtLaunch -or [bool]$primary['preeditObserved']) }
        if ($null -eq $imeEvidence['focusObserved'] -or -not [bool]$imeEvidence['focusObserved']) {
            $imeEvidence['focusObserved'] = ([bool]$primary['keyTargetReady'] -or [bool]$editFocusAtLaunch)
        }
        $primaryCommitOk = ([bool]$primary['commitObserved'] -and [int]$primary['commitHan'] -gt 0 -and [int]$primary['commitAsciiLetters'] -eq 0)
        if ($primaryCommitOk) {
            $screenW = [int][SlintDesktopProbe]::GetScreenWidth()
            $screenH = [int][SlintDesktopProbe]::GetScreenHeight()
            $sinkX = [Math]::Max(20, [Math]::Min(560, $screenW - 320))
            $sinkY = [Math]::Max(20, [Math]::Min(460, $screenH - 180))
            if ($script:sinkHwnd -eq 0) { $script:sinkHwnd = [long][SlintDesktopProbe]::CreateSinkWindow('Slint acceptance focus sink', $sinkX, $sinkY, 260, 120) }
            $blurOk = $false
            if ($script:sinkHwnd -ne 0) {
                [SlintDesktopProbe]::PumpMessages()
                [void][SlintDesktopProbe]::FocusWindow($script:sinkHwnd)
                $blurOk = Wait-DesktopUntil -Predicate { [SlintDesktopProbe]::GetForegroundWindowHandle() -eq $script:sinkHwnd -and [SlintDesktopProbe]::GetForegroundWindowHandle() -ne $appHwnd } -TimeoutMs 3000
            }
            $imeEvidence['blurObserved'] = [bool]$blurOk
            $refocusFg = $false
            if ($blurOk) {
                [void][SlintDesktopProbe]::FocusWindow($appHwnd)
                $refocusFg = Wait-DesktopUntil -Predicate { [SlintDesktopProbe]::GetForegroundWindowHandle() -eq $appHwnd } -TimeoutMs 4000
            }
            $imeEvidence['refocusForeground'] = [bool]$refocusFg
            if ($blurOk -and $refocusFg) {
                $editAfterFocus = Get-UiaEditState (Get-UiaRoot $appHwnd)
                if (-not [bool]$editAfterFocus['hasFocus'] -and $null -ne $editAfterFocus['bounds']) {
                    $rb = $editAfterFocus['bounds']
                    $rx = [int]$rb['x'] + [int]($rb['w'] / 2)
                    $ry = [int]$rb['y'] + [int]($rb['h'] / 2)
                    $imeEvidence['refocusClickUsed'] = [bool][SlintDesktopProbe]::SendMouseClick($rx, $ry)
                    Start-Sleep -Milliseconds 300
                }
                $layoutStillOk = Wait-DesktopUntil -Predicate {
                    $hkl = [SlintDesktopProbe]::GetThreadKeyboardLayout($appThread)
                    return ([SlintDesktopProbe]::LayoutLangId($hkl) -eq [int]$chosenLayout['LangId'] -and [SlintDesktopProbe]::IsImeLayout($hkl))
                } -TimeoutMs 3000
                if (-not $layoutStillOk) {
                    [void][SlintDesktopProbe]::RequestInputLanguage($appHwnd, [long]$chosenLayout['Hkl'])
                    $layoutStillOk = Wait-DesktopUntil -Predicate {
                        $hkl = [SlintDesktopProbe]::GetThreadKeyboardLayout($appThread)
                        return ([SlintDesktopProbe]::LayoutLangId($hkl) -eq [int]$chosenLayout['LangId'] -and [SlintDesktopProbe]::IsImeLayout($hkl))
                    } -TimeoutMs 3000
                }
                # A foreground transition can precede the new TSF context and Slint focus event.
                $inputReady = Wait-DesktopUntil -Predicate {
                    [SlintDesktopProbe]::PumpMessages()
                    $v = Get-UiaEditState (Get-UiaRoot $appHwnd)
                    return ($v['ok'] -and $v['hasFocus'] -and [string]$v['text'] -ceq [string]$primary['commitText'] -and
                        (Test-KeyTargetReady -Hwnd $appHwnd -LangId ([int]$chosenLayout['LangId'])))
                } -TimeoutMs 3000
                $imeEvidence['refocusInputReady'] = $inputReady
                if ($inputReady) {
                    $openRead = $false; $modeRead = $false
                    $openState = [SlintDesktopProbe]::ImeControl($appHwnd, 0x0005, 0, [ref]$openRead)
                    $modeState = [SlintDesktopProbe]::ImeControl($appHwnd, 0x0001, 0, [ref]$modeRead)
                    $imeEvidence['refocusImeOpen'] = ($openRead -and $openState -ne 0)
                    $imeEvidence['refocusNativeMode'] = ($modeRead -and ($modeState -band 1) -ne 0)
                    [void][SlintDesktopProbe]::SendScanKey([uint16]0x23)
                    Start-Sleep -Milliseconds 600
                }
                $refocusEdit = Get-UiaEditState (Get-UiaRoot $appHwnd)
                $refocusBefore = ''
                if ($refocusEdit['ok']) { $refocusBefore = [string]$refocusEdit['text'] }
                $imeEvidence['refocusValueBefore'] = $refocusBefore
                $refocusHanBefore = [int](Get-SlintTextEvidence $refocusBefore)['han']
                $refocusImage = Get-LineEditRegionImage -Hwnd $appHwnd -EditState $refocusEdit -Name 'ime-refocus-baseline.png'
                $refocusWindows = @(Get-VisibleWindowsSnapshot -OwnPid $PID -AppPid ([int]$app.Id))
                if ($layoutStillOk -and (Assert-AppForeground -Hwnd $appHwnd -TimeoutMs 2000)) {
                    $attempt3 = Invoke-ImeAttempt -Hwnd $appHwnd -LangId ([int]$chosenLayout['LangId']) -Letters 'shijie' -Prefix 'ime-refocus' -BaselineText $refocusBefore -PreviousHan $refocusHanBefore -BaselineImage $refocusImage -BaselineWindows $refocusWindows
                    $imeEvidence['refocusPreedit'] = [bool]$attempt3['preeditObserved']
                    $imeEvidence['refocusPreeditIsolated'] = [bool]$attempt3['preeditIsolated']
                    $imeEvidence['refocusCandidate'] = ([bool]$attempt3['candidateWindowVisible'] -and [bool]$attempt3['candidateWindowKnown'] -and [bool]$attempt3['candidateShotNonBlank'])
                    $imeEvidence['refocusHan'] = [int]$attempt3['commitHan']
                    $imeEvidence['refocusValueAfter'] = [string]$attempt3['commitText']
                    $imeEvidence['refocusPreeditText'] = [string]$attempt3['preeditText']
                    $imeEvidence['refocusAppended'] = ([bool]$attempt3['commitChanged'] -and
                        (Test-RefocusCommit $refocusBefore ([string]$attempt3['commitText'])))
                    $imeEvidence['refocusDetails'] = [ordered]@{
                        compositionLength = [int]$attempt3['compositionLength']
                        preeditVisualChanged = [int]$attempt3['preeditVisualChanged']
                        preeditUiaChanged = [bool]$attempt3['preeditUiaChanged']
                        preeditHan = [int]$attempt3['preeditHan']
                        candidateWindowVisible = [bool]$attempt3['candidateWindowVisible']
                        candidateWindowKnown = [bool]$attempt3['candidateWindowKnown']
                        candidateShotNonBlank = [bool]$attempt3['candidateShotNonBlank']
                        candidateDetails = $attempt3['candidateDetails']
                        commitUiaAvailable = [bool]$attempt3['commitUiaAvailable']
                        commitHan = [int]$attempt3['commitHan']
                        commitAsciiLetters = [int]$attempt3['commitAsciiLetters']
                        commitChanged = [bool]$attempt3['commitChanged']
                        preeditScreenshot = [string]$attempt3['preeditScreenshot']
                        candidateScreenshot = [string]$attempt3['candidateScreenshot']
                        commitScreenshot = [string]$attempt3['commitScreenshot']
                    }
                }
            }
        }
        # In TSF mode there may be no separate enumerable candidate HWND. Record selection
        # independently of visibility by repeating exactly the original sequence with key 2.
        $imeEvidence['numberedChoice'] = $false
        if ($primaryCommitOk -and [bool]$imeEvidence['refocusForeground'] -and
            (Test-KeyTargetReady -Hwnd $appHwnd -LangId ([int]$chosenLayout['LangId']))) {
            [void][SlintDesktopProbe]::SendScanKey([uint16]0x1B)
            Start-Sleep -Milliseconds 250
            [void][SlintDesktopProbe]::SendHotkey([uint16[]]@(0x11), [uint16]0x41)
            Start-Sleep -Milliseconds 100
            [void][SlintDesktopProbe]::SendScanKey([uint16]0x08)
            $cleared = Wait-DesktopUntil -Predicate {
                $v = Get-UiaEditState (Get-UiaRoot $appHwnd)
                return ($v['ok'] -and [string]$v['text'] -ceq '')
            } -TimeoutMs 2500
            if ($cleared) {
                $empty = Get-UiaEditState (Get-UiaRoot $appHwnd)
                $beforeChoice = Get-LineEditRegionImage -Hwnd $appHwnd -EditState $empty -Name 'ime-choice-baseline.png'
                $winBefore = @(Get-VisibleWindowsSnapshot -OwnPid $PID -AppPid ([int]$app.Id))
                $second = Invoke-ImeAttempt -Hwnd $appHwnd -LangId ([int]$chosenLayout['LangId']) -Letters 'nihao' -Choice 2 -Prefix 'ime-second' -BaselineText '' -PreviousHan 0 -BaselineImage $beforeChoice -BaselineWindows $winBefore
                $imeEvidence['secondPreedit'] = [string]$second['preeditText']
                $imeEvidence['secondKey'] = [string]$second['commitSelectionKey']
                $imeEvidence['secondCommit'] = [string]$second['commitText']
                $imeEvidence['numberedChoice'] = (([string]$second['commitSelectionKey'] -eq '2') -and
                    (Test-NumberedChoice $primary['preeditText'] $second['preeditText'] $primary['commitText'] $second['commitText']))
            }
        }
        if (-not [bool]$primary['commitObserved'] -and [bool]$imeEvidence['layoutActivated']) {
            if (Test-KeyTargetReady -Hwnd $appHwnd -LangId ([int]$chosenLayout['LangId'])) { [void][SlintDesktopProbe]::SendScanKey([uint16]0x1B) }
        }
    }

    # Restore the original thread keyboard layout on the app window.
    if ($null -ne $chosenLayout -and $originalThreadHkl -ne 0) {
        $origLangId = [int][SlintDesktopProbe]::LayoutLangId($originalThreadHkl)
        $origIsIme = [bool][SlintDesktopProbe]::IsImeLayout($originalThreadHkl)
        $currentHkl = [long][SlintDesktopProbe]::GetThreadKeyboardLayout($appThread)
        if ([int][SlintDesktopProbe]::LayoutLangId($currentHkl) -eq [int]$chosenLayout['LangId']) {
            [void][SlintDesktopProbe]::RequestInputLanguage($appHwnd, $originalThreadHkl)
        }
        $imeEvidence['layoutRestored'] = Wait-DesktopUntil -Predicate {
            $cur = [long][SlintDesktopProbe]::GetThreadKeyboardLayout($appThread)
            return ([int][SlintDesktopProbe]::LayoutLangId($cur) -eq $origLangId -and [bool][SlintDesktopProbe]::IsImeLayout($cur) -eq $origIsIme)
        } -TimeoutMs 4000
    }

    # Desktop control behavior.
    $langToggle = [ordered]@{ ok = $false; reason = 'not-run'; enName = ''; zhName = ''; settingsAfterEn = ''; settingsAfterZh = '' }
    $capToggle = [ordered]@{ ok = $false; reason = 'not-run'; statusOn = ''; statusOff = '' }
    $hideResult = [ordered]@{ ok = $false; reason = 'not-run' }
    if ($uiaReady) {
        $clickEn = Invoke-UiaButtonClick -Hwnd $appHwnd -Name 'EN'
        if (-not $clickEn.ok) {
            $langToggle['reason'] = [string]$clickEn.reason
        } else {
            $enOk = Wait-DesktopUntil -Predicate {
                $snap = Get-UiaSnapshot (Get-UiaRoot $appHwnd)
                return @($snap['buttons'] | Where-Object { [string]$_.Name -ceq '中文' }).Count -eq 1
            } -TimeoutMs 4000
            if ($enOk) { $langToggle['enName'] = '中文' }
            $langToggle['settingsAfterEn'] = Read-ProfileLanguage $localAppData
            [void](Save-WindowScreenshot -Hwnd $appHwnd -Name 'desktop-language-en.png')
            if ($enOk -and [string]$langToggle['settingsAfterEn'] -ceq 'en-US') {
                $clickZh = Invoke-UiaButtonClick -Hwnd $appHwnd -Name '中文'
                if (-not $clickZh.ok) {
                    $langToggle['reason'] = [string]$clickZh.reason
                } else {
                    $zhOk = Wait-DesktopUntil -Predicate {
                        $snap = Get-UiaSnapshot (Get-UiaRoot $appHwnd)
                        return @($snap['buttons'] | Where-Object { [string]$_.Name -ceq 'EN' }).Count -eq 1
                    } -TimeoutMs 4000
                    if ($zhOk) { $langToggle['zhName'] = 'EN' }
                    $langToggle['settingsAfterZh'] = Read-ProfileLanguage $localAppData
                    if ($zhOk -and [string]$langToggle['settingsAfterZh'] -ceq 'zh-CN') {
                        $langToggle['ok'] = $true
                        $langToggle['reason'] = 'language-toggled'
                    } else {
                        $langToggle['reason'] = 'zh-restore-mismatch'
                    }
                }
            } else {
                $langToggle['reason'] = 'en-toggle-mismatch'
            }
        }

        $clickOn = Invoke-UiaButtonClick -Hwnd $appHwnd -Name '开启记录'
        if (-not $clickOn.ok) {
            $capToggle['reason'] = [string]$clickOn.reason
        } else {
            $onOk = Wait-DesktopUntil -Predicate {
                $snap = Get-UiaSnapshot (Get-UiaRoot $appHwnd)
                return @($snap['buttons'] | Where-Object { [string]$_.Name -ceq '暂停记录' }).Count -eq 1
            } -TimeoutMs 4000
            if ($onOk) {
                $snapOn = Get-UiaSnapshot (Get-UiaRoot $appHwnd)
                $capToggle['statusOn'] = (@($snapOn['texts']) -join ' | ')
            }
            $clickOff = Invoke-UiaButtonClick -Hwnd $appHwnd -Name '暂停记录'
            if (-not $clickOff.ok) {
                $capToggle['reason'] = [string]$clickOff.reason
            } else {
                $offOk = Wait-DesktopUntil -Predicate {
                    $snap = Get-UiaSnapshot (Get-UiaRoot $appHwnd)
                    return @($snap['buttons'] | Where-Object { [string]$_.Name -ceq '开启记录' }).Count -eq 1
                } -TimeoutMs 4000
                if ($offOk) {
                    $snapOff = Get-UiaSnapshot (Get-UiaRoot $appHwnd)
                    $capToggle['statusOff'] = (@($snapOff['texts']) -join ' | ')
                    $capToggle['ok'] = $true
                    $capToggle['reason'] = 'capture-toggled'
                } else {
                    $capToggle['reason'] = 'capture-off-name-missing'
                }
            }
        }

        $clickHide = Invoke-UiaButtonClick -Hwnd $appHwnd -Name '隐藏'
        if (-not $clickHide.ok) {
            $hideResult['reason'] = [string]$clickHide.reason
        } else {
            $hideOk = Wait-DesktopUntil -Predicate { -not [SlintDesktopProbe]::IsVisible($appHwnd) } -TimeoutMs 3000
            if ($hideOk) {
                $hideResult['ok'] = $true
                $hideResult['reason'] = 'window-hidden'
            } else {
                $hideResult['reason'] = 'window-still-visible'
            }
        }
    }
    $desktopEvidence['languageToggle'] = $langToggle
    $desktopEvidence['captureToggle'] = $capToggle
    $desktopEvidence['hideButton'] = $hideResult
    if (-not $uiaReady) { Set-ItemStatus $desktopItems 'controls' 'unavailable' 'uia-unavailable' }
    elseif (-not [bool]$desktopEvidence['inventoryMatch']) { Set-ItemStatus $desktopItems 'controls' 'fail' 'controls-inventory-mismatch' }
    elseif (-not [bool]$langToggle['ok']) { Set-ItemStatus $desktopItems 'controls' 'fail' ('language-toggle:' + [string]$langToggle['reason']) }
    elseif (-not [bool]$capToggle['ok']) { Set-ItemStatus $desktopItems 'controls' 'fail' ('capture-toggle:' + [string]$capToggle['reason']) }
    elseif (-not [bool]$hideResult['ok']) { Set-ItemStatus $desktopItems 'controls' 'fail' ('hide-button:' + [string]$hideResult['reason']) }
    else { Set-ItemStatus $desktopItems 'controls' 'pass' 'inventory-language-capture-hide' }

    $screenW2 = [int][SlintDesktopProbe]::GetScreenWidth()
    $screenH2 = [int][SlintDesktopProbe]::GetScreenHeight()
    if ($script:sinkHwnd -eq 0) {
        $sinkX2 = [Math]::Max(20, [Math]::Min(560, $screenW2 - 320))
        $sinkY2 = [Math]::Max(20, [Math]::Min(460, $screenH2 - 180))
        $script:sinkHwnd = [long][SlintDesktopProbe]::CreateSinkWindow('Slint acceptance focus sink', $sinkX2, $sinkY2, 260, 120)
    }
    $hotkeyMods = [uint16[]]@(0x11, 0x10)
    $hotkeyAfterHide = $false
    if ($script:sinkHwnd -ne 0) {
        [SlintDesktopProbe]::PumpMessages()
        [void][SlintDesktopProbe]::FocusWindow($script:sinkHwnd)
        $sinkFg = Wait-DesktopUntil -Predicate { [SlintDesktopProbe]::GetForegroundWindowHandle() -eq $script:sinkHwnd } -TimeoutMs 2500
        if ($sinkFg -and -not [SlintDesktopProbe]::IsVisible($appHwnd)) {
            [void][SlintDesktopProbe]::SendHotkey($hotkeyMods, [uint16]0x77)
            $hotkeyAfterHide = Wait-DesktopUntil -Predicate { [SlintDesktopProbe]::IsVisible($appHwnd) } -TimeoutMs 5000
            if ($hotkeyAfterHide) { [void](Assert-AppForeground -Hwnd $appHwnd -TimeoutMs 2000) }
        }
    }
    $desktopEvidence['hotkeyAfterHide'] = [bool]$hotkeyAfterHide

    $wmCloseHide = $false
    $aliveAfterClose = $false
    $hotkeyAfterClose = $false
    if ([SlintDesktopProbe]::IsVisible($appHwnd)) {
        [void][SlintDesktopProbe]::PostClose($appHwnd)
        $wmCloseHide = Wait-DesktopUntil -Predicate { -not [SlintDesktopProbe]::IsVisible($appHwnd) } -TimeoutMs 3000
        $app.Refresh()
        $aliveAfterClose = -not $app.HasExited
    }
    if ($aliveAfterClose -and $script:sinkHwnd -ne 0) {
        [SlintDesktopProbe]::PumpMessages()
        [void][SlintDesktopProbe]::FocusWindow($script:sinkHwnd)
        $sinkFg2 = Wait-DesktopUntil -Predicate { [SlintDesktopProbe]::GetForegroundWindowHandle() -eq $script:sinkHwnd } -TimeoutMs 2500
        if ($sinkFg2 -and $wmCloseHide) {
            [void][SlintDesktopProbe]::SendHotkey($hotkeyMods, [uint16]0x77)
            $hotkeyAfterClose = Wait-DesktopUntil -Predicate { [SlintDesktopProbe]::IsVisible($appHwnd) } -TimeoutMs 5000
            if ($hotkeyAfterClose) { [void](Assert-AppForeground -Hwnd $appHwnd -TimeoutMs 2000) }
        }
    }
    $desktopEvidence['wmCloseHide'] = [bool]$wmCloseHide
    $desktopEvidence['aliveAfterClose'] = [bool]$aliveAfterClose
    $desktopEvidence['hotkeyAfterClose'] = [bool]$hotkeyAfterClose
    $hideHotkeyPartOk = $true
    if ([bool]$hideResult['ok']) { $hideHotkeyPartOk = [bool]$hotkeyAfterHide }
    elseif ([bool]$uiaReady) { $hideHotkeyPartOk = $false }
    if ($hideHotkeyPartOk -and $wmCloseHide -and $aliveAfterClose -and $hotkeyAfterClose) {
        Set-ItemStatus $desktopItems 'closeAndReopen' 'pass' 'hide-close-hotkey-verified'
    } elseif (-not $hideHotkeyPartOk) {
        Set-ItemStatus $desktopItems 'closeAndReopen' 'fail' 'hotkey-did-not-show-hidden-window'
    } elseif (-not $wmCloseHide) {
        Set-ItemStatus $desktopItems 'closeAndReopen' 'fail' 'wm-close-did-not-hide-window'
    } elseif (-not $aliveAfterClose) {
        Set-ItemStatus $desktopItems 'closeAndReopen' 'fail' 'process-exited-on-close'
    } else {
        Set-ItemStatus $desktopItems 'closeAndReopen' 'fail' 'hotkey-did-not-reopen-closed-window'
    }

    $exitRelaunch = [ordered]@{ ok = $false; reason = 'not-run'; exitCode = $null; relaunchTitle = ''; relaunchVisible = $false; relaunchForeground = $false; relaunchMs = -1; relaunchScreenshot = ''; relaunchScreenshotNonBlank = $false; relaunchSettingsLanguage = '' }
    if (-not $uiaReady) {
        $exitRelaunch['reason'] = 'uia-unavailable'
        Set-ItemStatus $desktopItems 'exitAndRelaunch' 'unavailable' 'uia-unavailable'
    } else {
        $clickExit = Invoke-UiaButtonClick -Hwnd $appHwnd -Name '退出'
        if (-not $clickExit.ok) {
            $exitRelaunch['reason'] = 'exit-click:' + [string]$clickExit.reason
            Set-ItemStatus $desktopItems 'exitAndRelaunch' 'fail' ('exit-click:' + [string]$clickExit.reason)
        } else {
            $exited = $false
            $exitWait = [Diagnostics.Stopwatch]::StartNew()
            while ($exitWait.ElapsedMilliseconds -lt 8000 -and [DateTime]::UtcNow -lt $script:deadlineUtc) {
                $app.Refresh()
                if ($app.HasExited) { $exited = $true; break }
                Start-Sleep -Milliseconds 100
            }
            if (-not $exited) {
                $exitRelaunch['reason'] = 'exit-button-did-not-exit'
                Set-ItemStatus $desktopItems 'exitAndRelaunch' 'fail' 'exit-button-did-not-exit'
            } else {
                $exitCode = [int]$app.ExitCode
                $exitRelaunch['exitCode'] = $exitCode
                if ($exitCode -ne 0) {
                    $exitRelaunch['reason'] = 'exit-code-nonzero'
                    Set-ItemStatus $desktopItems 'exitAndRelaunch' 'fail' 'exit-code-nonzero'
                } else {
                    $relaunchStart = [Diagnostics.Stopwatch]::StartNew()
                    $app2 = Start-DesktopApp -ExePath $exeFull -LocalAppData $localAppData -WorkDir $script:profileRoot
                    $win2 = Wait-DesktopWindow -Process $app2 -TimeoutMs 30000
                    if ($null -eq $win2) {
                        $relaunchReason = 'relaunch-window-not-found'
                        if ($app2.HasExited) { $relaunchReason = 'relaunch-exited' }
                        $exitRelaunch['reason'] = $relaunchReason
                        Set-ItemStatus $desktopItems 'exitAndRelaunch' 'fail' $relaunchReason
                    } else {
                        $exitRelaunch['relaunchMs'] = [int]$relaunchStart.ElapsedMilliseconds
                        $exitRelaunch['relaunchTitle'] = [string]$win2.Title
                        $exitRelaunch['relaunchVisible'] = [bool]$win2.Visible
                        $relaunchHwnd = [long]$win2.Hwnd
                        $exitRelaunch['relaunchForeground'] = [bool](Assert-AppForeground -Hwnd $relaunchHwnd -TimeoutMs 4000)
                        $shot2 = Save-WindowScreenshot -Hwnd $relaunchHwnd -Name 'desktop-relaunch.png'
                        if ($null -ne $shot2) {
                            $exitRelaunch['relaunchScreenshot'] = [string]$shot2.File
                            $exitRelaunch['relaunchScreenshotNonBlank'] = [bool]$shot2.NonBlank
                        }
                        $exitRelaunch['relaunchSettingsLanguage'] = Read-ProfileLanguage $localAppData
                        if ([string]$exitRelaunch['relaunchTitle'] -ceq 'Paste3000' -and [bool]$exitRelaunch['relaunchVisible'] -and [bool]$exitRelaunch['relaunchForeground'] -and [bool]$exitRelaunch['relaunchScreenshotNonBlank'] -and [string]$exitRelaunch['relaunchSettingsLanguage'] -ceq 'zh-CN') {
                            $exitRelaunch['ok'] = $true
                            $exitRelaunch['reason'] = 'exit-relaunch-verified'
                            Set-ItemStatus $desktopItems 'exitAndRelaunch' 'pass' 'exit-relaunch-verified'
                        } else {
                            $exitRelaunch['reason'] = 'relaunch-state-mismatch'
                            Set-ItemStatus $desktopItems 'exitAndRelaunch' 'fail' 'relaunch-state-mismatch'
                        }
                    }
                }
            }
        }
    }
    $desktopEvidence['exitAndRelaunch'] = $exitRelaunch
} catch {
    if ($script:fatalCategory -eq '') {
        $message = [string]$_.Exception.Message
        if ($message -match '^([A-Z_]+):([a-z0-9-]+)') {
            $script:fatalCategory = $Matches[1] + ':' + $Matches[2]
        } else {
            $safe = $message
            if ($null -ne $localAppData) { $safe = $safe.Replace($localAppData, '<profile>') }
            if ($null -ne $script:profileRoot) { $safe = $safe.Replace($script:profileRoot, '<profile>') }
            $safe = $safe.Replace($outFull, '<out>').Replace($runnerTempFull, '<temp>')
            if ($safe.Length -gt 240) { $safe = $safe.Substring(0, 240) }
            $script:fatalCategory = 'unexpected:' + $safe
        }
    }
} finally {
    $cleanupOk = $true
    foreach ($proc in $script:owned) {
        try {
            $proc.Refresh()
            if (-not $proc.HasExited) {
                $proc.Kill()
                [void]$proc.WaitForExit(5000)
            }
        } catch {
            $cleanupOk = $false
        }
        try { $proc.Dispose() } catch { }
    }
    if ($script:sinkHwnd -ne 0) {
        try { [void][SlintDesktopProbe]::DestroyWindowHandle($script:sinkHwnd) } catch { $cleanupOk = $false }
    }
    if ($null -ne $script:profileRoot) {
        try {
            if ([IO.Directory]::Exists($script:profileRoot)) {
                $deleted = $false
                for ($i = 0; $i -lt 5 -and -not $deleted; $i++) {
                    try { [IO.Directory]::Delete($script:profileRoot, $true); $deleted = $true } catch { Start-Sleep -Milliseconds 200 }
                }
                if (-not $deleted -and [IO.Directory]::Exists($script:profileRoot)) { $cleanupOk = $false } else { $script:profileRemoved = $true }
            } else {
                $script:profileRemoved = $true
            }
        } catch {
            $cleanupOk = $false
        }
    }
    $script:cleanupOk = $cleanupOk
}

if ($script:fatalCategory -ne '') {
    $alreadyFail = $false
    foreach ($name in @('launch', 'screenshot', 'controls', 'closeAndReopen', 'exitAndRelaunch')) {
        if ([string]$desktopItems[$name]['status'] -eq 'fail') { $alreadyFail = $true }
    }
    $markedAbort = $false
    foreach ($name in @('launch', 'screenshot', 'controls', 'closeAndReopen', 'exitAndRelaunch')) {
        if ([string]$desktopItems[$name]['reason'] -eq 'not-run') {
            if (-not $alreadyFail -and -not $markedAbort) {
                $desktopItems[$name] = @{ status = 'fail'; reason = 'aborted' }
                $markedAbort = $true
            } else {
                $desktopItems[$name] = @{ status = 'unavailable'; reason = 'not-reached' }
            }
        }
    }
}

$imeReport = Resolve-SlintImeReport -Evidence $imeEvidence
$desktopReport = Resolve-SlintDesktopReport -Items $desktopItems
$exitCode = Get-SlintAcceptanceExitCode -DesktopStatus ([string]$desktopReport['status']) -ImeStatus ([string]$imeReport['status']) -CleanupOk ([bool]$script:cleanupOk)

$artifacts = @()
try {
    $artifacts = @(Get-ChildItem -LiteralPath $outFull -File | Where-Object { $_.Extension -eq '.png' } | ForEach-Object { [string]$_.Name } | Sort-Object)
} catch { }

$report = [ordered]@{
    schemaVersion = 1
    generatedAtUtc = [DateTime]::UtcNow.ToString('o')
    elapsedMs = [int]$timer.ElapsedMilliseconds
    runner = [ordered]@{
        githubActions = ($env:GITHUB_ACTIONS -ceq 'true')
        runnerEnvironment = [string]$env:RUNNER_ENVIRONMENT
        runnerOs = [string]$env:RUNNER_OS
        userInteractive = [bool][Environment]::UserInteractive
        sessionIdPositive = ($sessionId -gt 0)
        apartmentState = $apartmentState
        powershellEdition = [string]$PSVersionTable.PSEdition
        powershellVersion = [string]$PSVersionTable.PSVersion
        uiaAssemblies = [bool]$script:uiaAssemblies
    }
    input = [ordered]@{
        exeName = $exeName
        exeBytes = $exeBytes
        exeSha256 = $exeSha256
    }
    provision = $provision
    desktop = [ordered]@{
        status = [string]$desktopReport['status']
        stage = [string]$desktopReport['stage']
        reason = [string]$desktopReport['reason']
        items = $desktopItems
        evidence = $desktopEvidence
    }
    ime = [ordered]@{
        status = [string]$imeReport['status']
        stage = [string]$imeReport['stage']
        reason = [string]$imeReport['reason']
        items = $imeReport['items']
        evidence = $imeEvidence
    }
    fatal = $script:fatalCategory
    cleanup = [ordered]@{
        ok = [bool]$script:cleanupOk
        profileRemoved = [bool]$script:profileRemoved
    }
    artifacts = $artifacts
}
$reportPath = Join-Path $outFull 'slint-desktop-acceptance.json'
$tmpPath = $reportPath + '.tmp'
try {
    [IO.File]::WriteAllText($tmpPath, ($report | ConvertTo-Json -Depth 8), [Text.UTF8Encoding]::new($false))
    [IO.File]::Move($tmpPath, $reportPath)
} catch {
    if ([IO.File]::Exists($tmpPath)) { try { [IO.File]::Delete($tmpPath) } catch { } }
    Write-Output 'FAIL report: could not write acceptance report'
    exit $script:ExitInput
}
Write-Output ("SLINT_DESKTOP_ACCEPTANCE desktop={0} ime={1} exit={2} report=slint-desktop-acceptance.json" -f [string]$desktopReport['status'], [string]$imeReport['status'], $exitCode)
exit $exitCode
