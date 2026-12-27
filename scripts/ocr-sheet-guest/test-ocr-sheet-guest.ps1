param(
    [Parameter(Mandatory=$true)][string]$Exe,
    [Parameter(Mandatory=$true)][string]$OutDir
)
$ErrorActionPreference = 'Stop'

# Disposable GitHub-hosted Windows runner only. Never touches a real desktop,
# user clipboard history or account on a developer machine.
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') {
    throw 'unsupported: disposable GitHub-hosted Windows runner required.'
}
if (![Environment]::UserInteractive -or (Get-Process -Id $PID).SessionId -eq 0) {
    throw 'unsupported: interactive guest session required for real clipboard paste.'
}
if (-not $env:RUNNER_TEMP -or -not (Test-Path -LiteralPath $env:RUNNER_TEMP -PathType Container)) {
    throw 'unsupported: RUNNER_TEMP required.'
}
$exePath = (Resolve-Path -LiteralPath $Exe -ErrorAction Stop).Path
$outPath = [IO.Path]::GetFullPath($OutDir)
New-Item -ItemType Directory -Path $outPath -Force | Out-Null
$here = $PSScriptRoot
$specPath = Join-Path $here 'sheet_spec.json'
$spec = Get-Content -Raw -LiteralPath $specPath -Encoding UTF8 | ConvertFrom-Json

function Find-LibreOffice {
    foreach ($path in @('C:\Program Files\LibreOffice\program\soffice.exe', 'C:\Program Files (x86)\LibreOffice\program\soffice.exe')) {
        if (Test-Path -LiteralPath $path -PathType Leaf) { return $path }
    }
    foreach ($root in @('HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*', 'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*')) {
        $entry = Get-ItemProperty -Path $root -ErrorAction SilentlyContinue |
            Where-Object { $_.DisplayName -like 'LibreOffice*' -and $_.InstallLocation } |
            Select-Object -First 1
        if ($entry) {
            $candidate = Join-Path ([string]$entry.InstallLocation) 'program\soffice.exe'
            if (Test-Path -LiteralPath $candidate -PathType Leaf) { return $candidate }
        }
    }
    $command = Get-Command soffice.exe -ErrorAction SilentlyContinue
    if ($command) { return $command.Source }
    return $null
}

$soffice = Find-LibreOffice
if (-not $soffice) {
    throw 'unsupported: LibreOffice not installed. Install it in CI with: choco install libreoffice -y'
}
$loDir = Split-Path -Parent $soffice
$loPython = Join-Path $loDir 'python.exe'
if (-not (Test-Path -LiteralPath $loPython -PathType Leaf)) {
    throw 'unsupported: LibreOffice bundled python.exe missing (required for python+UNO).'
}
$unoProbe = Start-Process -FilePath $loPython -ArgumentList '-c','"import uno"' -Wait -PassThru -NoNewWindow
if ($unoProbe.ExitCode -ne 0) { throw 'unsupported: LibreOffice python cannot import uno.' }

Add-Type -AssemblyName System.Drawing
function New-SheetPng([string]$target) {
    $png = $spec.png
    $bmp = New-Object System.Drawing.Bitmap -ArgumentList @([int]$png.width, [int]$png.height)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    try {
        $g.Clear([System.Drawing.Color]::White)
        $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
        $g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAliasGridFit
        $cols = @($png.columns | ForEach-Object { [int]$_ })
        $rows = @($png.rows | ForEach-Object { [int]$_ })
        $x0 = $cols[0]; $x1 = $cols[-1]; $y0 = $rows[0]; $y1 = $rows[-1]
        $pen = New-Object System.Drawing.Pen -ArgumentList @([System.Drawing.Color]::Black, [float]$png.line_width)
        try {
            # Solid black horizontal rules span all three columns.
            foreach ($y in $rows) { $g.DrawLine($pen, $x0, [int]$y, $x1, [int]$y) }
            # Title row has no internal vertical rules; outer frame stays closed.
            for ($i = 0; $i -lt $cols.Count; $i++) {
                $top = if ($i -eq 0 -or $i -eq $cols.Count - 1) { $y0 } else { $rows[1] }
                $g.DrawLine($pen, [int]$cols[$i], [int]$top, [int]$cols[$i], [int]$y1)
            }
        } finally { $pen.Dispose() }
        $format = New-Object System.Drawing.StringFormat
        $format.Alignment = [System.Drawing.StringAlignment]::Center
        $format.LineAlignment = [System.Drawing.StringAlignment]::Center
        try {
            $titleFont = New-Object System.Drawing.Font -ArgumentList @([string]$png.font_family, [float]$png.title_font_px, [System.Drawing.FontStyle]::Bold, [System.Drawing.GraphicsUnit]::Pixel)
            $cellFont = New-Object System.Drawing.Font -ArgumentList @([string]$png.font_family, [float]$png.cell_font_px, [System.Drawing.FontStyle]::Bold, [System.Drawing.GraphicsUnit]::Pixel)
            try {
                $titleRect = New-Object System.Drawing.RectangleF -ArgumentList @([float]$x0, [float]$rows[0], [float]($x1 - $x0), [float]($rows[1] - $rows[0]))
                $g.DrawString([string]$spec.grid[0][0], $titleFont, [System.Drawing.Brushes]::Black, $titleRect, $format)
                for ($r = 1; $r -lt $spec.grid.Count; $r++) {
                    for ($c = 0; $c -lt 3; $c++) {
                        $text = [string]$spec.grid[$r][$c]
                        if ([string]::IsNullOrEmpty($text)) { continue }
                        $rect = New-Object System.Drawing.RectangleF -ArgumentList @([float]$cols[$c], [float]$rows[$r], [float]($cols[$c + 1] - $cols[$c]), [float]($rows[$r + 1] - $rows[$r]))
                        $g.DrawString($text, $cellFont, [System.Drawing.Brushes]::Black, $rect, $format)
                    }
                }
            } finally { $titleFont.Dispose(); $cellFont.Dispose() }
        } finally { $format.Dispose() }
        $bmp.Save($target, [System.Drawing.Imaging.ImageFormat]::Png)
    } finally { $g.Dispose(); $bmp.Dispose() }
}

$resolvedTemp = (Resolve-Path -LiteralPath $env:RUNNER_TEMP).Path
$sheetRoot = Join-Path $env:RUNNER_TEMP ('paste3000-sheet-' + [Guid]::NewGuid().ToString('N').ToLowerInvariant())
New-Item -ItemType Directory -Path $sheetRoot -Force | Out-Null
$resolvedRoot = (Resolve-Path -LiteralPath $sheetRoot).Path
if (-not $resolvedRoot.StartsWith($resolvedTemp + '\', [StringComparison]::OrdinalIgnoreCase)) {
    throw 'BLOCK: sheet root escaped RUNNER_TEMP.'
}
$inputPng = Join-Path $sheetRoot 'input.png'
$resultPath = Join-Path $sheetRoot 'result.json'
$donePath = Join-Path $sheetRoot 'done'
$calcOut = Join-Path $outPath 'calc-paste.json'
$sheetOut = Join-Path $outPath 'sheet.json'
$runnerPath = Join-Path $sheetRoot 'runner.json'
$beforeHash = $null
$afterHash = $null
$harnessError = $null
$doneWritten = $false
$app = $null
$oldRoot = $env:PASTE3000_SHEET_ROOT

try {
    New-SheetPng $inputPng
    Copy-Item -LiteralPath $inputPng -Destination (Join-Path $outPath 'input.png')
    $beforeHash = (Get-FileHash -LiteralPath $inputPng -Algorithm SHA256).Hash.ToLowerInvariant()

    $env:PASTE3000_SHEET_ROOT = $sheetRoot
    # Exact application invocation contract agreed with the main session.
    $app = Start-Process -FilePath $exePath -ArgumentList '--ocr-table-guest' -PassThru

    $sw = [Diagnostics.Stopwatch]::StartNew()
    while (-not (Test-Path -LiteralPath $resultPath -PathType Leaf)) {
        $app.Refresh()
        if ($app.HasExited) { throw "BLOCK: application exited $($app.ExitCode) before writing result.json." }
        if ($sw.Elapsed.TotalSeconds -gt 45) { throw 'unsupported: result.json not written within 45s.' }
        Start-Sleep -Milliseconds 200
    }
    $parsed = Get-Content -Raw -LiteralPath $resultPath -Encoding UTF8 | ConvertFrom-Json
    if ($null -eq $parsed) { throw 'unsupported: result.json is not a JSON object.' }
    $afterHash = (Get-FileHash -LiteralPath $inputPng -Algorithm SHA256).Hash.ToLowerInvariant()

    if ($parsed.structured -ne $true) { throw 'No verified table. Skip paste and score recognized words only.' }
    # Real Calc paste from the system clipboard, never TSV-to-cell construction.
    $port = Get-Random -Minimum 20000 -Maximum 60000
    $pyArgs = @(
        ('"' + (Join-Path $here 'verify_calc_paste.py') + '"'),
        '--soffice', ('"' + $soffice + '"'),
        '--port', "$port",
        '--profile', ('"' + (Join-Path $sheetRoot 'lo-profile') + '"'),
        '--out', ('"' + $calcOut + '"')
    )
    $py = Start-Process -FilePath $loPython -ArgumentList $pyArgs -WindowStyle Hidden -PassThru `
        -RedirectStandardOutput (Join-Path $sheetRoot 'calc-stdout.txt') `
        -RedirectStandardError (Join-Path $sheetRoot 'calc-stderr.txt')
    if (-not $py.WaitForExit(35000)) {
        Stop-Process -Id $py.Id -Force
        throw 'BLOCK: LibreOffice Calc UNO paste timed out.'
    }
    if (-not (Test-Path -LiteralPath $calcOut -PathType Leaf)) {
        throw 'unsupported: LibreOffice Calc paste produced no evidence file.'
    }
    $afterHash = (Get-FileHash -LiteralPath $inputPng -Algorithm SHA256).Hash.ToLowerInvariant()
    Set-Content -LiteralPath $donePath -Value 'done' -Encoding ASCII
    $doneWritten = $true
} catch {
    $harnessError = ($_ | Out-String).Trim()
} finally {
    if (-not $doneWritten) { Set-Content -LiteralPath $donePath -Value 'done' -Encoding ASCII }
    if ($null -ne $app) {
        $app.Refresh()
        if (-not $app.HasExited) {
            if (-not $app.WaitForExit(15000)) { Stop-Process -Id $app.Id -Force }
        }
    }
    if ($null -ne $oldRoot) { $env:PASTE3000_SHEET_ROOT = $oldRoot } else { Remove-Item Env:PASTE3000_SHEET_ROOT -ErrorAction SilentlyContinue }
}

$scoreResultPath = $resultPath
if (-not (Test-Path -LiteralPath $resultPath -PathType Leaf)) {
    '{}' | Set-Content -LiteralPath $scoreResultPath -Encoding utf8NoBOM
} else {
    try { $null = Get-Content -Raw -LiteralPath $resultPath -Encoding UTF8 | ConvertFrom-Json -ErrorAction Stop }
    catch {
        $harnessError = (($harnessError + "`n" + ($_ | Out-String).Trim())).Trim()
        $scoreResultPath = Join-Path $sheetRoot 'result-unparsed.json'
        '{}' | Set-Content -LiteralPath $scoreResultPath -Encoding utf8NoBOM
    }
}
if (-not (Test-Path -LiteralPath $calcOut -PathType Leaf)) {
    @{ paste_executed = $false; error = 'Calc paste evidence missing' } | ConvertTo-Json | Set-Content -LiteralPath $calcOut -Encoding utf8NoBOM
}
@{
    github_actions = $env:GITHUB_ACTIONS
    runner_environment = $env:RUNNER_ENVIRONMENT
    runner_os = $env:RUNNER_OS
    sheet_root = $sheetRoot
    sheet_root_under_runner_temp = $true
    exe = $exePath
    lo_soffice = $soffice
    lo_python = $loPython
    done_file = $donePath
    harness_error = $harnessError
} | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $runnerPath -Encoding utf8NoBOM

$scoreArgs = @(
    ('"' + (Join-Path $here 'sheet_spec.py') + '"'),
    '--spec', ('"' + $specPath + '"'),
    '--result', ('"' + $scoreResultPath + '"'),
    '--calc', ('"' + $calcOut + '"'),
    '--png-before', ([string]$beforeHash),
    '--png-after', ([string]$afterHash),
    '--runner-json', ('"' + $runnerPath + '"'),
    '--out', ('"' + $sheetOut + '"')
)
$scorePython = (Get-Command python -ErrorAction SilentlyContinue).Source
if (-not $scorePython) { throw 'unsupported: Python 3 required for scoring (use actions/setup-python@v5 in CI).' }
$score = Start-Process -FilePath $scorePython -ArgumentList $scoreArgs -Wait -PassThru -NoNewWindow
if ($score.ExitCode -notin @(0, 2)) { throw "BLOCK: scoring failed with exit $($score.ExitCode)." }
$report = Get-Content -Raw -LiteralPath $sheetOut -Encoding UTF8 | ConvertFrom-Json
if ($report.status -ne 'pass') {
    throw "$($report.status): $($report.reason)"
}
Write-Host "PASS text_score=$($report.scores.text_score) layout_score=$($report.scores.layout_score) title_span=$($report.scores.title_span) sheet=$sheetOut"
