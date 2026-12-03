param([string]$ResourceDir)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
if (-not $ResourceDir) { $ResourceDir = Join-Path $root 'local\zh-CN' }
if (-not (Test-Path -LiteralPath (Join-Path $ResourceDir 'properties\LawnStrings.txt') -PathType Leaf) -or
    -not (Get-ChildItem -LiteralPath (Join-Path $ResourceDir 'data') -Filter '*.txt.local' -File -ErrorAction SilentlyContinue |
        Select-Object -First 1)) {
    return
}

$python = Join-Path $root 'local\font-tools\Scripts\python.exe'
if (-not (Test-Path -LiteralPath $python -PathType Leaf)) {
    $python = (Get-Command python -ErrorAction Stop).Source
}
& $python (Join-Path $PSScriptRoot 'Prepare-Steam-Chinese.py') --refresh --output $ResourceDir
if ($LASTEXITCODE -ne 0) {
    throw 'Could not refresh Chinese game resources. See docs/i18n_plan.md.'
}
