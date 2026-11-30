[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$version = (Get-Content -LiteralPath (Join-Path $root 'VERSION') -Raw -Encoding UTF8).Trim()
if ($version -cnotmatch '\A[0-9][0-9A-Za-z.+-]*\z') {
    throw 'VERSION must contain a single version, for example 1.0.2.'
}

$resourceDir = Join-Path $root 'local\zh-CN'
$requiredResources = @('main.pak', 'properties/default.xml', 'properties/LawnStrings.txt', 'properties/pvz-portable.xml')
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
$windowsResources = @((Join-Path $resourceDir 'main.pak'), (Join-Path $resourceDir 'properties'), $fontDir)
$resourceFiles = @(Get-Item -LiteralPath $windowsResources[0]) +
    @(Get-ChildItem -LiteralPath $windowsResources[1..2] -Recurse -File)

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
if (-not $androidVcpkg) {
    throw 'Android needs a vcpkg Git checkout in local/vcpkg or at ANDROID_VCPKG_ROOT. See README.md.'
}
if (-not (Test-Path -LiteralPath (Join-Path $androidVcpkg 'scripts\buildsystems\vcpkg.cmake') -PathType Leaf) -or
    -not (Test-Path -LiteralPath (Join-Path $androidVcpkg '.git'))) {
    throw "Android vcpkg path '$androidVcpkg' must be a standalone vcpkg Git checkout. Use local/vcpkg or set ANDROID_VCPKG_ROOT. See README.md."
}
$androidVcpkg = (Resolve-Path -LiteralPath $androidVcpkg).Path
$git = (Get-Command git.exe -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
$hasBaseline = & {
    $ErrorActionPreference = 'Continue'
    & $git -C $androidVcpkg cat-file -e "${vcpkgBaseline}:ports/sdl3/vcpkg.json" 2>$null
    $LASTEXITCODE -eq 0
}
if (-not $hasBaseline) {
    throw "Android vcpkg checkout '$androidVcpkg' is missing baseline $vcpkgBaseline. Fetch that commit before retrying."
}
if (-not (Test-Path -LiteralPath (Join-Path $androidVcpkg 'vcpkg.exe') -PathType Leaf)) {
    throw "Run bootstrap-vcpkg.bat in '$androidVcpkg' to initialize the Android vcpkg checkout."
}

$windowsTarget = 'x86_64-pc-windows-msvc'
$androidTarget = 'aarch64-linux-android'
$rustTargets = & rustup target list --installed
if ($LASTEXITCODE -ne 0) {
    throw 'Could not read the installed Rust targets.'
}
foreach ($target in @($windowsTarget, $androidTarget)) {
    if ($rustTargets -notcontains $target) {
        throw "Install the Rust target with: rustup target add $target"
    }
}

$windows = Join-Path $root 'build\windows\Release'
& (Join-Path $PSScriptRoot 'Build-Windows.ps1') -Configuration Release

$manifest = Join-Path $root 'server\Cargo.toml'
$cargoTarget = Join-Path $root 'server\target'
& cargo build --manifest-path $manifest --locked --release --features signaling --bin pvz-relay-signaling `
    --target $windowsTarget --target-dir $cargoTarget
if ($LASTEXITCODE -ne 0) {
    throw "Windows signaling build failed with exit code $LASTEXITCODE."
}

& cargo build --manifest-path $manifest --locked --release --features turn-server --bin pvz-turn `
    --target $windowsTarget --target-dir $cargoTarget
if ($LASTEXITCODE -ne 0) {
    throw "Windows TURN build failed with exit code $LASTEXITCODE."
}

$windowsVcpkg = $env:VCPKG_ROOT
Push-Location -LiteralPath $android
try {
    $env:VCPKG_ROOT = $androidVcpkg
    & $gradle ':app:assembleRelease' '--no-daemon' '--no-configuration-cache' '-PusePrebuiltLibs=false' "-PpvzGameResources=$resourceDir"
    if ($LASTEXITCODE -ne 0) {
        throw "Android build failed with exit code $LASTEXITCODE."
    }
} finally {
    $env:VCPKG_ROOT = $windowsVcpkg
    Pop-Location
}

$apk = Join-Path $android 'app\build\outputs\apk\release\app-release.apk'
$signal = Join-Path $cargoTarget "$windowsTarget\release\pvz-relay-signaling.exe"
$turn = Join-Path $cargoTarget "$windowsTarget\release\pvz-turn.exe"
$windowsFiles = @(
    (Join-Path $windows 'pvz-portable.exe')
    (Join-Path $windows 'pvz-relay-prototype.exe')
)
foreach ($file in ($windowsFiles + @($apk, $signal, $turn))) {
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) {
        throw "Expected build output is missing: $file"
    }
}

$windowsFiles += @(Get-ChildItem -LiteralPath $windows -Filter '*.dll' -File | ForEach-Object { $_.FullName })
$windowsFiles += @(
    (Join-Path $root 'LICENSE')
    (Join-Path $root 'COPYING')
)
$release = Join-Path $root 'release'
$windowsName = "pvz-windows-$version.zip"
$androidName = "pvz-android-$version.apk"
$signalName = "pvz-windows-server-$version.exe"
$turnName = "pvz-turn-$version.exe"

Add-Type -AssemblyName System.IO.Compression.FileSystem
function Assert-BundledResources($archive, $packageName) {
    $entries = [Collections.Generic.Dictionary[string, long]]::new([StringComparer]::Ordinal)
    foreach ($entry in $archive.Entries) {
        $entries[$entry.FullName.Replace('\', '/')] = $entry.Length
    }
    foreach ($file in $resourceFiles) {
        $relativePath = $file.FullName.Substring($resourceDir.Length + 1).Replace('\', '/')
        if (-not $entries.ContainsKey($relativePath) -or $entries[$relativePath] -ne $file.Length) {
            throw "$packageName is missing or has an incomplete resource: $relativePath"
        }
    }
}

$androidPackage = [IO.Compression.ZipFile]::OpenRead($apk)
try {
    $bundledResources = $androidPackage.GetEntry('assets/pvz-game-resources.zip')
    if ($null -eq $bundledResources -or $bundledResources.Length -eq 0) {
        throw 'The Android APK is missing its bundled game resources.'
    }
    $assetStream = $bundledResources.Open()
    try {
        $assetArchive = [IO.Compression.ZipArchive]::new($assetStream, [IO.Compression.ZipArchiveMode]::Read)
        try {
            Assert-BundledResources $assetArchive $androidName
        } finally {
            $assetArchive.Dispose()
        }
    } finally {
        $assetStream.Dispose()
    }
} finally {
    $androidPackage.Dispose()
}

$temporaryZip = Join-Path (Join-Path $root 'build') ("release-" + [Guid]::NewGuid().ToString('N') + '.zip')
try {
    Compress-Archive -LiteralPath ($windowsFiles + $windowsResources) -DestinationPath $temporaryZip
    $windowsPackage = [IO.Compression.ZipFile]::OpenRead($temporaryZip)
    try {
        Assert-BundledResources $windowsPackage $windowsName
    } finally {
        $windowsPackage.Dispose()
    }
    New-Item -ItemType Directory -Path $release -Force | Out-Null
    Move-Item -LiteralPath $temporaryZip -Destination (Join-Path $release $windowsName) -Force
    Copy-Item -LiteralPath $apk -Destination (Join-Path $release $androidName) -Force
    Copy-Item -LiteralPath $signal -Destination (Join-Path $release $signalName) -Force
    Copy-Item -LiteralPath $turn -Destination (Join-Path $release $turnName) -Force
} finally {
    if (Test-Path -LiteralPath $temporaryZip -PathType Leaf) {
        Remove-Item -LiteralPath $temporaryZip
    }
}

foreach ($name in @($windowsName, $androidName, $signalName, $turnName)) {
    Write-Output (Join-Path $release $name)
}
