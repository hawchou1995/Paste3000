# Pure contract checks for the Slint desktop acceptance script and its C# probe.
# No GUI, no process launch, no input synthesis, no IME or clipboard access.
$ErrorActionPreference = 'Stop'

$mainPath = Join-Path $PSScriptRoot 'Invoke-SlintDesktopAcceptance.ps1'
if (-not (Test-Path -LiteralPath $mainPath -PathType Leaf)) { throw "Missing acceptance script: $mainPath" }
. $mainPath

foreach ($name in @('Test-SlintDesktopGuestGuard', 'Test-SlintPathWithinBase', 'Select-SlintChineseImeLayout', 'Get-SlintTextEvidence', 'Test-SlintKnownImeWindow', 'Resolve-SlintImeReport', 'Resolve-SlintDesktopReport', 'Get-SlintAcceptanceExitCode')) {
    if ($null -eq (Get-Command $name -ErrorAction SilentlyContinue)) { throw "Pure contract function not loaded: $name" }
}

$probePath = Join-Path $PSScriptRoot 'SlintDesktopProbe.cs'
if (-not ('SlintDesktopProbe' -as [type])) { Add-Type -Path $probePath -ErrorAction Stop }

$script:passed = 0
function Assert-Contract([bool]$Condition, [string]$Name) {
    if (-not $Condition) { throw "Slint desktop contract failed: $Name" }
    $script:passed++
}

function New-GoodGuardArgs {
    return @{
        GitHubActions     = 'true'
        RunnerEnvironment = 'github-hosted'
        RunnerOs          = 'Windows'
        RunnerTemp        = 'C:\Users\runneradmin\AppData\Local\Temp'
        UserInteractive   = $true
        SessionId         = 1
        ApartmentState    = 'STA'
    }
}

$guardBase = New-GoodGuardArgs
Assert-Contract (Test-SlintDesktopGuestGuard @guardBase) 'valid hosted STA interactive guard accepted'

$guardMutations = @(
    @{ GitHubActions = 'false' },
    @{ GitHubActions = 'True' },
    @{ RunnerEnvironment = 'self-hosted' },
    @{ RunnerEnvironment = '' },
    @{ RunnerOs = 'Linux' },
    @{ RunnerOs = 'windows' },
    @{ RunnerTemp = 'relative\path' },
    @{ RunnerTemp = '\temp-only' },
    @{ RunnerTemp = '' },
    @{ RunnerTemp = 'C:\Temp"bad' },
    @{ UserInteractive = $false },
    @{ SessionId = 0 },
    @{ ApartmentState = 'MTA' },
    @{ ApartmentState = 'Unknown' }
)
foreach ($mutation in $guardMutations) {
    $case = New-GoodGuardArgs
    foreach ($key in $mutation.Keys) { $case[$key] = $mutation[$key] }
    Assert-Contract (-not (Test-SlintDesktopGuestGuard @case)) ("guard rejects mutation " + ($mutation.Keys -join ','))
    $accepted = Test-SlintDesktopGuestGuard `
        -GitHubActions $case.GitHubActions `
        -RunnerEnvironment $case.RunnerEnvironment `
        -RunnerOs $case.RunnerOs `
        -RunnerTemp $case.RunnerTemp `
        -UserInteractive $case.UserInteractive `
        -SessionId $case.SessionId `
        -ApartmentState $case.ApartmentState
    Assert-Contract (-not $accepted) ("guard named invocation rejects mutation " + ($mutation.Keys -join ','))
}

Assert-Contract (Test-SlintPathWithinBase -Path 'C:\Users\x\AppData\Local\Temp\out' -Base 'C:\Users\x\AppData\Local\Temp') 'child outdir accepted'
Assert-Contract (Test-SlintPathWithinBase -Path 'C:\Users\x\AppData\Local\Temp\out\deep' -Base 'C:\Users\x\AppData\Local\Temp') 'nested outdir accepted'
Assert-Contract (-not (Test-SlintPathWithinBase -Path 'C:\Users\x\AppData\Local\Temp' -Base 'C:\Users\x\AppData\Local\Temp')) 'base itself rejected'
Assert-Contract (-not (Test-SlintPathWithinBase -Path 'C:\Users\x\AppData\Local\Temp2\out' -Base 'C:\Users\x\AppData\Local\Temp')) 'sibling prefix rejected'
Assert-Contract (-not (Test-SlintPathWithinBase -Path 'relative\out' -Base 'C:\Users\x\AppData\Local\Temp')) 'relative path rejected'
Assert-Contract (-not (Test-SlintPathWithinBase -Path 'C:\Users\x\AppData\Local\Temp\out' -Base 'relative')) 'relative base rejected'
Assert-Contract (-not (Test-SlintPathWithinBase -Path '' -Base 'C:\Users\x\AppData\Local\Temp')) 'empty path rejected'

$layouts = @(
    @{ Hkl = 0x04090409; LangId = 0x0409; IsIme = $false },
    @{ Hkl = 0x04040404; LangId = 0x0404; IsIme = $true },
    @{ Hkl = 0x08040804; LangId = 0x0804; IsIme = $true },
    @{ Hkl = 0x04110411; LangId = 0x0411; IsIme = $true }
)
$selected = Select-SlintChineseImeLayout -Layouts $layouts
Assert-Contract ($null -ne $selected -and [int]$selected['LangId'] -eq 0x0804) 'zh-CN 0x0804 preferred over other Chinese layouts'
$selectedZhTw = Select-SlintChineseImeLayout -Layouts @($layouts[1], $layouts[0])
Assert-Contract ($null -ne $selectedZhTw -and [int]$selectedZhTw['LangId'] -eq 0x0404) 'other Chinese IME layout accepted as fallback'
Assert-Contract ($null -eq (Select-SlintChineseImeLayout -Layouts @($layouts[0], $layouts[3]))) 'English and Japanese rejected'
Assert-Contract ($null -eq (Select-SlintChineseImeLayout -Layouts @(@{ Hkl = 0x08040804; LangId = 0x0804; IsIme = $false }))) 'non-IME zh-CN layout rejected'
Assert-Contract ($null -eq (Select-SlintChineseImeLayout -Layouts @())) 'empty layout list returns null'

$empty = Get-SlintTextEvidence ''
Assert-Contract ($empty['chars'] -eq 0 -and $empty['han'] -eq 0 -and $empty['asciiLetters'] -eq 0) 'empty text evidence'
$pinyin = Get-SlintTextEvidence 'nihao'
Assert-Contract ($pinyin['han'] -eq 0 -and $pinyin['asciiLetters'] -eq 5 -and $pinyin['nonAscii'] -eq 0) 'pinyin is ASCII'
$han = Get-SlintTextEvidence '你好'
Assert-Contract ($han['han'] -eq 2 -and $han['asciiLetters'] -eq 0 -and $han['nonAscii'] -eq 2) 'Han text evidence'
$mixed = Get-SlintTextEvidence '你好abc'
Assert-Contract ($mixed['han'] -eq 2 -and $mixed['asciiLetters'] -eq 3) 'mixed text evidence'
$punct = Get-SlintTextEvidence '，。'
Assert-Contract ($punct['han'] -eq 0 -and $punct['nonAscii'] -eq 2) 'non-Han non-ASCII punctuation is not Han'

Assert-Contract (Test-SlintKnownImeWindow -ProcessName 'ChsIME.exe' -ClassName 'Whatever' -Title '') 'ChsIME classified as IME UI'
Assert-Contract (Test-SlintKnownImeWindow -ProcessName 'TextInputHost.exe' -ClassName 'Windows.UI.Core.CoreWindow' -Title '') 'TextInputHost classified as IME UI'
Assert-Contract (Test-SlintKnownImeWindow -ProcessName 'unknown.exe' -ClassName 'IME' -Title '') 'IME window class classified'
Assert-Contract (Test-SlintKnownImeWindow -ProcessName 'unknown.exe' -ClassName 'Windows.UI.Core.CoreWindow' -Title 'Microsoft Text Input Application') 'Text input CoreWindow classified'
Assert-Contract (-not (Test-SlintKnownImeWindow -ProcessName 'notepad.exe' -ClassName 'Notepad' -Title 'x')) 'unrelated window rejected'
Assert-Contract (-not (Test-SlintKnownImeWindow -ProcessName 'app.exe' -ClassName 'Windows.UI.Core.CoreWindow' -Title 'Settings')) 'unrelated CoreWindow rejected'

function New-GoodImeEvidence {
    return [ordered]@{
        layoutAvailable         = $true
        layoutActivated         = $true
        defaultFocus            = $true
        focusObserved           = $true
        inputFocusReady         = $true
        uiaAvailable            = $true
        preeditVisualAvailable  = $true
        preeditVisualChanged    = 420
        preeditUiaChanged       = $false
        preeditHan              = 0
        asciiDirectInput        = $false
        compositionLength       = 5
        candidateWindowVisible  = $true
        candidateWindowKnown    = $true
        candidateShotNonBlank   = $true
        immCandidateCount       = 0
        commitUiaAvailable      = $true
        commitHan               = 2
        commitAsciiLetters      = 0
        commitChanged           = $true
        blurObserved            = $true
        refocusForeground       = $true
        refocusPreedit          = $true
        refocusPreeditIsolated  = $true
        refocusCandidate        = $true
        refocusHan              = 4
        refocusAppended         = $true
    }
}

function Assert-ImeCase {
    param([string]$Name, [hashtable]$Mutations, [string]$Item, [string]$ItemStatus, [string]$ItemReason, [string]$Overall, [string]$Stage)
    $evidence = New-GoodImeEvidence
    foreach ($key in $Mutations.Keys) { $evidence[$key] = $Mutations[$key] }
    $report = Resolve-SlintImeReport -Evidence $evidence
    Assert-Contract ([string]$report['status'] -eq $Overall) ("$Name overall=" + [string]$report['status'])
    Assert-Contract ([string]$report['stage'] -eq $Stage) ("$Name stage=" + [string]$report['stage'])
    Assert-Contract ([string]$report['items'][$Item]['status'] -eq $ItemStatus) ("$Name item status=" + [string]$report['items'][$Item]['status'])
    Assert-Contract ([string]$report['items'][$Item]['reason'] -eq $ItemReason) ("$Name item reason=" + [string]$report['items'][$Item]['reason'])
}

$goodIme = Resolve-SlintImeReport -Evidence (New-GoodImeEvidence)
Assert-Contract ([string]$goodIme['status'] -eq 'pass' -and [string]$goodIme['stage'] -eq 'complete' -and [string]$goodIme['reason'] -eq 'verified') 'complete genuine IME evidence passes'
foreach ($item in @('layout', 'focus', 'preedit', 'candidate', 'commit', 'refocus')) {
    Assert-Contract ([string]$goodIme['items'][$item]['status'] -eq 'pass') "good item passes: $item"
}

Assert-ImeCase -Name 'no layout' -Mutations @{ layoutAvailable = $false } -Item 'layout' -ItemStatus 'unavailable' -ItemReason 'no-chinese-ime-layout' -Overall 'unavailable' -Stage 'layout'
Assert-ImeCase -Name 'switch failed' -Mutations @{ layoutActivated = $false } -Item 'layout' -ItemStatus 'blocked' -ItemReason 'ime-layout-switch-failed' -Overall 'blocked' -Stage 'layout'
Assert-ImeCase -Name 'focus not observed' -Mutations @{ defaultFocus = $false; focusObserved = $false } -Item 'focus' -ItemStatus 'unavailable' -ItemReason 'focus-observation-unavailable' -Overall 'unavailable' -Stage 'focus'
Assert-ImeCase -Name 'default focus missing' -Mutations @{ defaultFocus = $false } -Item 'focus' -ItemStatus 'fail' -ItemReason 'default-focus-not-acquired' -Overall 'fail' -Stage 'focus'
Assert-ImeCase -Name 'focus blocked' -Mutations @{ inputFocusReady = $false } -Item 'preedit' -ItemStatus 'blocked' -ItemReason 'line-edit-focus-unavailable' -Overall 'blocked' -Stage 'preedit'
Assert-ImeCase -Name 'ascii direct input' -Mutations @{ asciiDirectInput = $true } -Item 'preedit' -ItemStatus 'fail' -ItemReason 'ascii-direct-input' -Overall 'fail' -Stage 'preedit'
Assert-ImeCase -Name 'no observation channel' -Mutations @{ preeditVisualAvailable = $false; uiaAvailable = $false } -Item 'preedit' -ItemStatus 'unavailable' -ItemReason 'preedit-observation-unavailable' -Overall 'unavailable' -Stage 'preedit'
Assert-ImeCase -Name 'no preedit signal' -Mutations @{ preeditVisualChanged = 0; preeditUiaChanged = $false } -Item 'preedit' -ItemStatus 'fail' -ItemReason 'no-preedit-observed' -Overall 'fail' -Stage 'preedit'
Assert-ImeCase -Name 'visual only without IME' -Mutations @{ preeditVisualChanged = 420; preeditUiaChanged = $false; compositionLength = 0; candidateWindowVisible = $false } -Item 'preedit' -ItemStatus 'fail' -ItemReason 'preedit-without-ime-composition' -Overall 'fail' -Stage 'preedit'
Assert-ImeCase -Name 'uia preedit text qualifies as IME signal' -Mutations @{ preeditVisualChanged = 0; preeditUiaChanged = $true; preeditHan = 0 } -Item 'preedit' -ItemStatus 'pass' -ItemReason 'preedit-observed' -Overall 'pass' -Stage 'complete'
Assert-ImeCase -Name 'preedit committed Han early' -Mutations @{ preeditHan = 2 } -Item 'preedit' -ItemStatus 'fail' -ItemReason 'preedit-not-isolated' -Overall 'fail' -Stage 'preedit'
Assert-ImeCase -Name 'candidate list alone cannot prove visibility' -Mutations @{ candidateWindowVisible = $false; candidateWindowKnown = $false; candidateShotNonBlank = $false; immCandidateCount = 4 } -Item 'candidate' -ItemStatus 'unavailable' -ItemReason 'candidate-ui-not-observed' -Overall 'unavailable' -Stage 'candidate'
Assert-ImeCase -Name 'two distinct physical selections without a separate HWND' -Mutations @{ candidateWindowVisible = $false; candidateWindowKnown = $false; candidateShotNonBlank = $false; numberedChoice = $true; refocusCandidate = $false } -Item 'candidate' -ItemStatus 'pass' -ItemReason 'two-distinct-numbered-commits' -Overall 'pass' -Stage 'complete'
Assert-Contract (Test-SegmentedPinyin "ni'hao" 'nihao' '') 'pinyin boundary observed via actual Slint text'
Assert-Contract (Test-SegmentedPinyin "你好shi'jie" 'shijie' '你好') 'refocus preserves existing text'
Assert-Contract (-not (Test-SegmentedPinyin 'nihao' 'nihao' '')) 'raw ASCII is not segmented composition'
Assert-Contract (-not (Test-SegmentedPinyin "你好sshi'jie" 'shijie' '你好')) 'stray Latin prefix is a failure'
Assert-Contract (Test-RefocusCommit '你好' '你好世界') 'exact appended phrase'
Assert-Contract (-not (Test-RefocusCommit '你好' '你好s世界')) 'stray Latin text after refocus'
Assert-Contract (-not (Test-RefocusCommit '你好' '世界')) 'original text lost after refocus'
Assert-Contract (-not (Test-SegmentedPinyin "ni'hao" 'shijie' '')) 'different preedit is not the typed pinyin'
Assert-Contract (Test-NumberedChoice "ni'hao" "ni'hao" '你好' '拟好') 'distinct numbered Chinese choices'
Assert-Contract (-not (Test-NumberedChoice "ni'hao" "ni'hao" '你好' '你好')) 'same output does not prove two choices'
Assert-Contract (-not (Test-NumberedChoice "ni'hao" "ni'hao" '你好' '你好2')) 'typed digits are not a candidate'
Assert-ImeCase -Name 'candidate window unknown' -Mutations @{ candidateWindowKnown = $false; refocusCandidate = $false } -Item 'candidate' -ItemStatus 'unavailable' -ItemReason 'candidate-window-unclassified' -Overall 'unavailable' -Stage 'candidate'
Assert-ImeCase -Name 'candidate screenshot blank' -Mutations @{ candidateShotNonBlank = $false } -Item 'candidate' -ItemStatus 'unavailable' -ItemReason 'candidate-screenshot-unavailable' -Overall 'unavailable' -Stage 'candidate'
Assert-ImeCase -Name 'candidate not observed' -Mutations @{ candidateWindowVisible = $false; candidateWindowKnown = $false; candidateShotNonBlank = $false; refocusCandidate = $false } -Item 'candidate' -ItemStatus 'unavailable' -ItemReason 'candidate-ui-not-observed' -Overall 'unavailable' -Stage 'candidate'
Assert-ImeCase -Name 'commit readback missing' -Mutations @{ commitUiaAvailable = $false } -Item 'commit' -ItemStatus 'unavailable' -ItemReason 'text-readback-unavailable' -Overall 'unavailable' -Stage 'commit'
Assert-ImeCase -Name 'commit no Han' -Mutations @{ commitHan = 0 } -Item 'commit' -ItemStatus 'fail' -ItemReason 'commit-not-han' -Overall 'fail' -Stage 'commit'
Assert-ImeCase -Name 'commit ascii mixed' -Mutations @{ commitAsciiLetters = 2 } -Item 'commit' -ItemStatus 'fail' -ItemReason 'commit-not-han' -Overall 'fail' -Stage 'commit'
Assert-ImeCase -Name 'commit unchanged' -Mutations @{ commitChanged = $false } -Item 'commit' -ItemStatus 'fail' -ItemReason 'commit-not-han' -Overall 'fail' -Stage 'commit'
Assert-ImeCase -Name 'blur missing' -Mutations @{ blurObserved = $false } -Item 'refocus' -ItemStatus 'blocked' -ItemReason 'blur-not-observed' -Overall 'blocked' -Stage 'refocus'
Assert-ImeCase -Name 'refocus missing' -Mutations @{ refocusForeground = $false } -Item 'refocus' -ItemStatus 'blocked' -ItemReason 'refocus-not-acquired' -Overall 'blocked' -Stage 'refocus'
Assert-ImeCase -Name 'refocus preedit missing' -Mutations @{ refocusPreedit = $false } -Item 'refocus' -ItemStatus 'fail' -ItemReason 'refocus-preedit-missing' -Overall 'fail' -Stage 'refocus'
Assert-ImeCase -Name 'refocus preedit not isolated' -Mutations @{ refocusPreeditIsolated = $false } -Item 'refocus' -ItemStatus 'fail' -ItemReason 'refocus-preedit-not-isolated' -Overall 'fail' -Stage 'refocus'
Assert-ImeCase -Name 'refocus candidate missing' -Mutations @{ refocusCandidate = $false } -Item 'refocus' -ItemStatus 'fail' -ItemReason 'refocus-candidate-missing' -Overall 'fail' -Stage 'refocus'
Assert-ImeCase -Name 'refocus not appended' -Mutations @{ refocusAppended = $false } -Item 'refocus' -ItemStatus 'fail' -ItemReason 'refocus-commit-not-appended' -Overall 'fail' -Stage 'refocus'
Assert-ImeCase -Name 'refocus same Han count' -Mutations @{ refocusHan = 2 } -Item 'refocus' -ItemStatus 'fail' -ItemReason 'refocus-commit-not-appended' -Overall 'fail' -Stage 'refocus'

function New-GoodDesktopItems {
    return [ordered]@{
        launch = @{ status = 'pass'; reason = 'window-ready' }
        screenshot = @{ status = 'pass'; reason = 'window-captured' }
        controls = @{ status = 'pass'; reason = 'inventory-language-capture-hide' }
        closeAndReopen = @{ status = 'pass'; reason = 'hide-close-hotkey-verified' }
        exitAndRelaunch = @{ status = 'pass'; reason = 'exit-relaunch-verified' }
    }
}
$goodDesktop = Resolve-SlintDesktopReport -Items (New-GoodDesktopItems)
Assert-Contract ([string]$goodDesktop['status'] -eq 'pass' -and [string]$goodDesktop['stage'] -eq 'complete') 'complete desktop evidence passes'
$deskLaunchFail = New-GoodDesktopItems
$deskLaunchFail['launch'] = @{ status = 'fail'; reason = 'window-not-found' }
$r = Resolve-SlintDesktopReport -Items $deskLaunchFail
Assert-Contract ([string]$r['status'] -eq 'fail' -and [string]$r['stage'] -eq 'launch' -and [string]$r['reason'] -eq 'window-not-found') 'launch failure fails desktop'
$deskControlsUnavailable = New-GoodDesktopItems
$deskControlsUnavailable['controls'] = @{ status = 'unavailable'; reason = 'uia-unavailable' }
$r = Resolve-SlintDesktopReport -Items $deskControlsUnavailable
Assert-Contract ([string]$r['status'] -eq 'incomplete' -and [string]$r['stage'] -eq 'controls') 'unavailable control leaves desktop incomplete'
$deskCloseBlocked = New-GoodDesktopItems
$deskCloseBlocked['closeAndReopen'] = @{ status = 'blocked'; reason = 'sink-focus-unavailable' }
$r = Resolve-SlintDesktopReport -Items $deskCloseBlocked
Assert-Contract ([string]$r['status'] -eq 'incomplete' -and [string]$r['stage'] -eq 'closeAndReopen') 'blocked close leaves desktop incomplete'
$deskExitFail = New-GoodDesktopItems
$deskExitFail['exitAndRelaunch'] = @{ status = 'fail'; reason = 'exit-code-nonzero' }
$r = Resolve-SlintDesktopReport -Items $deskExitFail
Assert-Contract ([string]$r['status'] -eq 'fail' -and [string]$r['stage'] -eq 'exitAndRelaunch') 'exit failure fails desktop'

Assert-Contract ((Get-SlintAcceptanceExitCode -DesktopStatus 'pass' -ImeStatus 'pass' -CleanupOk $true) -eq 0) 'exit 0 for full pass'
Assert-Contract ((Get-SlintAcceptanceExitCode -DesktopStatus 'pass' -ImeStatus 'pass' -CleanupOk $false) -eq 7) 'exit 7 when cleanup fails'
Assert-Contract ((Get-SlintAcceptanceExitCode -DesktopStatus 'fail' -ImeStatus 'pass' -CleanupOk $true) -eq 5) 'exit 5 when desktop fails'
Assert-Contract ((Get-SlintAcceptanceExitCode -DesktopStatus 'pass' -ImeStatus 'unavailable' -CleanupOk $true) -eq 20) 'exit 20 when IME unavailable'
Assert-Contract ((Get-SlintAcceptanceExitCode -DesktopStatus 'pass' -ImeStatus 'blocked' -CleanupOk $true) -eq 20) 'exit 20 when IME blocked'
Assert-Contract ((Get-SlintAcceptanceExitCode -DesktopStatus 'incomplete' -ImeStatus 'pass' -CleanupOk $true) -eq 20) 'exit 20 when desktop incomplete'

# C# helper compiles and its pure helpers behave.
Assert-Contract ([int][SlintDesktopProbe]::LayoutLangId(0x04090804) -eq 0x0804) 'LayoutLangId extracts low word'
Assert-Contract ([int][SlintDesktopProbe]::LayoutLangId(0x04090409) -eq 0x0409) 'LayoutLangId extracts English id'
Assert-Contract (-not [SlintDesktopProbe]::IsImeLayout(0x04090409)) 'plain HKL is not an IME layout'

$a = [Array]::CreateInstance([byte], 16)
$b = [Array]::CreateInstance([byte], 16)
for ($i = 0; $i -lt 16; $i++) { $a[$i] = 10; $b[$i] = 10 }
Assert-Contract ([int][SlintDesktopProbe]::CountChangedPixels($a, $b, 2, 2, 8, 8, 30) -eq 0) 'identical pixels have zero diff'
$b[4] = 120
Assert-Contract ([int][SlintDesktopProbe]::CountChangedPixels($a, $b, 2, 2, 8, 8, 30) -eq 1) 'one changed pixel counted'
$c = [Array]::CreateInstance([byte], 16)
for ($i = 0; $i -lt 16; $i++) { $c[$i] = 10 }
$c[4] = 25
Assert-Contract ([int][SlintDesktopProbe]::CountChangedPixels($a, $c, 2, 2, 8, 8, 30) -eq 0) 'sub-threshold pixel change ignored'
Assert-Contract ([int][SlintDesktopProbe]::CountNonUniformPixels($a, 2, 2, 8) -eq 0) 'uniform bitmap detected'
$d = [Array]::CreateInstance([byte], 16)
for ($i = 0; $i -lt 16; $i++) { $d[$i] = 10 }
$d[12] = 200
Assert-Contract ([int][SlintDesktopProbe]::CountNonUniformPixels($d, 2, 2, 8) -eq 1) 'non-uniform pixel counted'
Assert-Contract ([int][SlintDesktopProbe]::CountChangedPixels($a, $b, 0, 2, 8, 8, 30) -eq -1) 'invalid dimensions rejected'
Assert-Contract ([int][SlintDesktopProbe]::CountChangedPixels($null, $b, 2, 2, 8, 8, 30) -eq -1) 'null buffer rejected'

if ($env:GITHUB_ACTIONS -ceq 'true' -and $env:RUNNER_ENVIRONMENT -ceq 'github-hosted' -and $env:RUNNER_OS -ceq 'Windows') {
    $hkls = [SlintDesktopProbe]::GetKeyboardLayouts()
    Assert-Contract ($null -ne $hkls -and $hkls -is [array]) 'keyboard layout list readable'
    $windows = [SlintDesktopProbe]::GetTopLevelWindows()
    Assert-Contract ($null -ne $windows -and $windows -is [array]) 'top-level window enumeration readable'
    Assert-Contract ([SlintDesktopProbe]::GetScreenWidth() -gt 0 -and [SlintDesktopProbe]::GetScreenHeight() -gt 0) 'screen metrics readable'
    Assert-Contract ([SlintDesktopProbe]::GetForegroundPid() -ge 0) 'foreground pid readable'
}

Write-Output ("PASS slint desktop acceptance contract: {0} assertions" -f $script:passed)
exit 0
