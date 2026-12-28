[CmdletBinding()]
param([string]$Version)

$ErrorActionPreference = 'Stop'
if (-not $Version) { $Version = Read-Host 'Version (for example 1.0.4)' }
$Version = $Version.Trim()
if ($Version -cnotmatch '\A[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?\z') {
    throw 'Enter a release version, for example 1.0.4 or 1.0.4-rc.1.'
}

$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
$client = Join-Path $root 'client'
$git = (Get-Command git.exe -CommandType Application).Source
$clientGitDir = & $git -C $client rev-parse --absolute-git-dir
if ($LASTEXITCODE -ne 0) { throw 'The client Git submodule is required.' }

function Copy-SourceFiles($source, $destination, $paths) {
    $files = & $git -C $source -c core.quotePath=false ls-files --cached --others --exclude-standard -- @paths
    if ($LASTEXITCODE -ne 0) { throw "Could not list source files under $source." }
    foreach ($relativePath in ($files | Select-Object -Unique)) {
        $file = Join-Path $source $relativePath
        if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { continue }
        $target = Join-Path $destination $relativePath
        New-Item -ItemType Directory -Path (Split-Path -Parent $target) -Force | Out-Null
        Copy-Item -LiteralPath $file -Destination $target
    }
}

$runId = [Guid]::NewGuid().ToString('N').Substring(0, 12)
$scratchParent = Join-Path $root 'build'
$scratch = Join-Path $scratchParent "version-$runId"
$outputParent = Join-Path $root "release\version-builds\$Version"
$output = Join-Path $outputParent $runId
$previousFontPython = $env:PVZ_RELAY_FONT_PYTHON
$previousAndroidVcpkg = $env:ANDROID_VCPKG_ROOT
$previousLinuxTools = $env:PVZ_RELAY_LINUX_TOOLS
$previousSigningProperties = $env:PVZ_RELAY_SIGNING_PROPERTIES

New-Item -ItemType Directory -Path $scratch | Out-Null
try {
    Copy-SourceFiles $root $scratch @(
        'Tools', 'config', 'server', 'LICENSE', 'COPYING',
        'deploy/chat-words.txt', 'assets/mod_assets', 'assets/widescreen_bush', 'assets/ui', 'assets/vfx'
    )
    $stagedClient = Join-Path $scratch 'client'
    Copy-SourceFiles $client $stagedClient @('.')
    # CMake queries the original commit metadata through this read-only Git pointer.
    [IO.File]::WriteAllText((Join-Path $stagedClient '.git'), "gitdir: $clientGitDir`n")
    Set-Content -LiteralPath (Join-Path $scratch 'VERSION') -Encoding Ascii -Value $Version

    $local = Join-Path $root 'local'
    $stagedLocal = New-Item -ItemType Directory -Path (Join-Path $scratch 'local')
    Copy-Item -LiteralPath (Join-Path $local 'zh-CN') -Destination $stagedLocal.FullName -Recurse
    $font = Join-Path $local 'zh-CN-font.ttf'
    if (Test-Path -LiteralPath $font -PathType Leaf) {
        Copy-Item -LiteralPath $font -Destination $stagedLocal.FullName
    } else {
        $migratedFont = Join-Path $local 'migration-sources\方正少儿_GBK.ttf'
        if (Test-Path -LiteralPath $migratedFont -PathType Leaf) {
            Copy-Item -LiteralPath $migratedFont -Destination (Join-Path $stagedLocal.FullName 'zh-CN-font.ttf')
        }
    }
    # The temporary source tree shares the original interpreter only for font generation.
    if (-not $previousFontPython) {
        $env:PVZ_RELAY_FONT_PYTHON = Join-Path $local 'font-tools\Scripts\python.exe'
    }

    $android = Join-Path $client 'android'
    $sdkProperties = Join-Path $android 'local.properties'
    if (Test-Path -LiteralPath $sdkProperties -PathType Leaf) {
        Copy-Item -LiteralPath $sdkProperties -Destination (Join-Path $stagedClient 'android')
    }
    if (-not $env:PVZ_RELAY_SIGNING_PROPERTIES) {
        $env:PVZ_RELAY_SIGNING_PROPERTIES = Join-Path $android 'keystore.properties'
    }
    $localVcpkg = Join-Path $local 'vcpkg'
    if (-not $env:ANDROID_VCPKG_ROOT -and (Test-Path -LiteralPath $localVcpkg -PathType Container)) {
        $env:ANDROID_VCPKG_ROOT = $localVcpkg
    }

    if (-not $env:PVZ_RELAY_LINUX_TOOLS) {
        $env:PVZ_RELAY_LINUX_TOOLS = Join-Path $root 'build\linux-tools'
    }
    & (Join-Path $scratch 'Tools\Scripts\Build-Release.ps1') | Out-Host
    $packages = Join-Path $scratch 'release'
    $apk = Get-ChildItem -LiteralPath $packages -Filter '*.apk' -File
    Rename-Item -LiteralPath $apk.FullName -NewName "pvz-android-arm64-$Version.apk"
    New-Item -ItemType Directory -Path $outputParent -Force | Out-Null
    Move-Item -LiteralPath $packages -Destination $output
    Write-Host "Version $Version output: $output"
} finally {
    $env:PVZ_RELAY_FONT_PYTHON = $previousFontPython
    $env:ANDROID_VCPKG_ROOT = $previousAndroidVcpkg
    $env:PVZ_RELAY_LINUX_TOOLS = $previousLinuxTools
    $env:PVZ_RELAY_SIGNING_PROPERTIES = $previousSigningProperties
    $resolvedScratch = (Resolve-Path -LiteralPath $scratch).Path
    $resolvedParent = (Resolve-Path -LiteralPath $scratchParent).Path
    if ((Split-Path -Parent $resolvedScratch) -eq $resolvedParent -and
        (Split-Path -Leaf $resolvedScratch) -ceq "version-$runId") {
        Remove-Item -LiteralPath $resolvedScratch -Recurse -Force
    }
}
