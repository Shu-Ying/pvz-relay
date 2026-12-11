[CmdletBinding()]
param([switch]$IncludeHdTextures = $true)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
$releaseVersion = (Get-Content -LiteralPath (Join-Path $root 'VERSION') -Raw -Encoding UTF8).Trim()
$resourceDir = Join-Path $root 'local\zh-CN'
& (Join-Path $PSScriptRoot 'Update-ChineseAssets.ps1') -ResourceDir $resourceDir
$requiredResources = @('main.pak', 'properties/default.xml', 'properties/LawnStrings.txt', 'properties/pvz-portable.xml')
if ($IncludeHdTextures) { $requiredResources += 'hd.pak' }
foreach ($relativePath in $requiredResources) {
    $resource = Join-Path $resourceDir $relativePath
    if (-not (Test-Path -LiteralPath $resource -PathType Leaf) -or (Get-Item -LiteralPath $resource).Length -eq 0) {
        throw "Missing or empty Chinese game resource: $resource. See docs/i18n_plan.md."
    }
}
$fontDir = Join-Path $resourceDir 'data'
if (-not (Test-Path -LiteralPath $fontDir -PathType Container) -or
    -not (Get-ChildItem -LiteralPath $fontDir -Filter '*.txt.local' -File) -or
    -not (Get-ChildItem -LiteralPath $fontDir -Filter '*.png' -File)) {
    throw "Missing Chinese font descriptors or images in $fontDir. See docs/i18n_plan.md."
}

$android = Join-Path $root 'client\android'
$gradle = Join-Path $android 'gradlew.bat'
$vcpkgBaseline = (Get-Content -LiteralPath (Join-Path $root 'client\vcpkg-configuration.json') -Raw -Encoding UTF8 |
    ConvertFrom-Json).'default-registry'.baseline
$localVcpkg = Join-Path $root 'local\vcpkg'
$androidVcpkg = if ($env:ANDROID_VCPKG_ROOT) {
    $env:ANDROID_VCPKG_ROOT
} elseif (Test-Path -LiteralPath $localVcpkg -PathType Container) {
    $localVcpkg
} else {
    $env:VCPKG_ROOT
}
if (-not $androidVcpkg -or
    -not (Test-Path -LiteralPath (Join-Path $androidVcpkg 'scripts\buildsystems\vcpkg.cmake') -PathType Leaf) -or
    -not (Test-Path -LiteralPath (Join-Path $androidVcpkg '.git'))) {
    throw 'Set ANDROID_VCPKG_ROOT to the Android vcpkg Git checkout or put it in local/vcpkg. See README.md.'
}
$androidVcpkg = (Resolve-Path -LiteralPath $androidVcpkg).Path
$hasBaseline = & {
    $ErrorActionPreference = 'Continue'
    & git.exe -C $androidVcpkg cat-file -e "${vcpkgBaseline}:ports/sdl3/vcpkg.json" 2>$null
    $LASTEXITCODE -eq 0
}
if (-not $hasBaseline) {
    throw "Android vcpkg checkout '$androidVcpkg' is missing baseline $vcpkgBaseline."
}
if (-not (Test-Path -LiteralPath (Join-Path $androidVcpkg 'vcpkg.exe') -PathType Leaf)) {
    throw "Run bootstrap-vcpkg.bat in '$androidVcpkg'."
}

$rustTargets = & rustup target list --installed
if ($LASTEXITCODE -ne 0) {
    throw 'Could not read the installed Rust targets.'
}
if ($rustTargets -notcontains 'aarch64-linux-android') {
    throw 'Install the Rust target with: rustup target add aarch64-linux-android'
}

$gradleArgs = @(':app:assembleRelease', '--max-workers=2', '--no-daemon', '--no-configuration-cache',
    '-PusePrebuiltLibs=false', "-PpvzGameResources=$resourceDir")
if ($IncludeHdTextures) {
    $gradleArgs += '-PpvzIncludeHdTextures=true'
}
$previousVcpkg = $env:VCPKG_ROOT
$previousReleaseVersion = $env:PVZ_RELAY_RELEASE_VERSION
Push-Location -LiteralPath $android
try {
    $env:VCPKG_ROOT = $androidVcpkg
    $env:PVZ_RELAY_RELEASE_VERSION = $releaseVersion
    & $gradle @gradleArgs
    if ($LASTEXITCODE -ne 0) {
        throw "Android build failed with exit code $LASTEXITCODE."
    }
} finally {
    $env:VCPKG_ROOT = $previousVcpkg
    $env:PVZ_RELAY_RELEASE_VERSION = $previousReleaseVersion
    Pop-Location
}

$apkDir = Join-Path $android 'app\build\outputs\apk\release'
$metadata = Get-Content -LiteralPath (Join-Path $apkDir 'output-metadata.json') -Raw | ConvertFrom-Json
$expectedId = 'io.github.shuying.pvzrelay'
if ($metadata.applicationId -ne $expectedId -or @($metadata.elements).Count -ne 1) {
    throw "Expected one APK for $expectedId in $apkDir."
}
$apk = Join-Path $apkDir $metadata.elements[0].outputFile
if (-not (Test-Path -LiteralPath $apk -PathType Leaf)) {
    throw "Expected APK is missing: $apk"
}
Add-Type -AssemblyName System.IO.Compression.FileSystem
$package = [IO.Compression.ZipFile]::OpenRead($apk)
try {
    $asset = $package.GetEntry('assets/pvz-game-resources.zip')
    if ($null -eq $asset -or $asset.Length -eq 0) {
        throw "The Android APK is missing its bundled game resources: $apk"
    }
} finally {
    $package.Dispose()
}
$releaseDir = Join-Path $root 'release'
New-Item -Path $releaseDir -ItemType Directory -Force | Out-Null
[xml]$appStrings = Get-Content -LiteralPath (Join-Path $android 'app\src\main\res\values\strings.xml') -Raw -Encoding UTF8
$appName = $appStrings.SelectSingleNode('/resources/string[@name="app_name"]').InnerText
$outputApk = Join-Path $releaseDir "$appName.apk"
Copy-Item -LiteralPath $apk -Destination $outputApk -Force
Write-Host "Android APK ($expectedId): $outputApk"
