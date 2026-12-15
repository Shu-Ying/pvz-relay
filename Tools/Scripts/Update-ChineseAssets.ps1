param([string]$ResourceDir)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
if (-not $ResourceDir) { $ResourceDir = Join-Path $root 'local\zh-CN' }
if (-not (Test-Path -LiteralPath (Join-Path $ResourceDir 'properties\LawnStrings.txt') -PathType Leaf) -or
    -not (Get-ChildItem -LiteralPath (Join-Path $ResourceDir 'data') -Filter '*.txt.local' -File -ErrorAction SilentlyContinue |
        Select-Object -First 1)) {
    return
}

# A copied virtual environment can point to a missing base interpreter.
$candidates = @(
    $env:PVZ_RELAY_FONT_PYTHON
    Join-Path $root 'local\font-tools\Scripts\python.exe'
    Get-Command python.exe -CommandType Application -All -ErrorAction SilentlyContinue |
        Select-Object -ExpandProperty Source
)
$python = $null
$diagnostics = @()
foreach ($candidate in ($candidates | Where-Object { $_ } | Select-Object -Unique)) {
    if ($candidate -like '*\Microsoft\WindowsApps\python.exe' -or
        -not (Test-Path -LiteralPath $candidate -PathType Leaf)) { continue }
    # PowerShell 5.1 treats redirected native stderr as error records.
    $ErrorActionPreference = 'Continue'
    try {
        $probe = & $candidate -B -c 'import sys; sys.exit(2) if sys.version_info < (3, 10) else None; from PIL import Image, ImageFont' 2>&1
        $code = $LASTEXITCODE
    } catch {
        $diagnostics += "$candidate - $_"
        continue
    } finally {
        $ErrorActionPreference = 'Stop'
    }
    if ($code -eq 0) {
        $python = $candidate
        break
    }
    $diagnostics += "$candidate (exit $code) $($probe -join ' ')"
    # An up-to-date resource stamp does not require Pillow.
    if (!$python -and "$probe" -match 'ModuleNotFoundError.*PIL') { $python = $candidate }
}
$newline = [Environment]::NewLine
if (!$python) {
    throw "No usable Python 3.10+ for Chinese resources. Check PATH and local\font-tools.$newline$($diagnostics -join $newline)"
}

$ErrorActionPreference = 'Continue'
try {
    $output = & $python (Join-Path $PSScriptRoot 'Prepare-Steam-Chinese.py') --refresh --output $ResourceDir 2>&1
    $code = $LASTEXITCODE
} finally {
    $ErrorActionPreference = 'Stop'
}
if ($code -ne 0) {
    throw "Chinese resource refresh failed (exit $code). Python: $python${newline}Resources: $ResourceDir$newline$($output -join $newline)"
}
if ($output) { $output | Write-Host }
