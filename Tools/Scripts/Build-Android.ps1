[CmdletBinding()]
param(
    [switch]$IncludeHdTextures = $true,
    [switch]$DisableLto,
    [switch]$NativeOnly,
    [switch]$KeepDaemon,
    [switch]$FastVerify,
    [switch]$ForceVcpkgInstall,
    [switch]$NoSccache,
    [string]$CmakeArgs = '',
    [int]$MaxWorkers = 0
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'Vcpkg-CacheHelper.ps1')

if ($FastVerify) {
    $DisableLto = $true
    $NativeOnly = $true
    $KeepDaemon = $true
}

$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
$releaseVersion = (Get-Content -LiteralPath (Join-Path $root 'VERSION') -Raw -Encoding UTF8).Trim()
$resourceDir = Join-Path $root 'local\zh-CN'
$zombieFile = $null
$mapFile = $null

if (-not $NativeOnly) {
    & (Join-Path $PSScriptRoot 'Update-ChineseAssets.ps1') -ResourceDir $resourceDir
    $requiredResources = @('main.pak', 'properties/default.xml', 'properties/LawnStrings.txt', 'properties/pvz-portable.xml', 'data/zh-CN-font.ttf')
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
    $zombiePack = Join-Path $resourceDir 'ext_zombies.pak'
    if (Test-Path -LiteralPath $zombiePack -PathType Leaf) {
        $candidateZombie = Get-Item -LiteralPath $zombiePack
        if ($candidateZombie.Length -gt 0) {
            $zombieFile = $candidateZombie
            Write-Host "Optional ext_zombies.pak detected: $zombiePack ($($zombieFile.Length) bytes) - will bundle into APK assets/ext_zombies.pak (unpacked to bundled/ext_zombies.pak)."
        } else {
            Write-Host "Optional ext_zombies.pak is empty ($zombiePack); skipping."
        }
    } else {
        Write-Host "Optional ext_zombies.pak not found at $zombiePack; building APK without bundled extension zombies."
    }
    $mapPack = Join-Path $resourceDir 'ext_maps.pak'
    if (Test-Path -LiteralPath $mapPack -PathType Leaf) {
        $candidateMap = Get-Item -LiteralPath $mapPack
        if ($candidateMap.Length -gt 0) {
            $mapFile = $candidateMap
            Write-Host "Optional ext_maps.pak detected: $mapPack ($($mapFile.Length) bytes) - will bundle into APK assets/ext_maps.pak (unpacked to bundled/ext_maps.pak)."
        } else {
            Write-Host "Optional ext_maps.pak is empty ($mapPack); skipping."
        }
    } else {
        Write-Host "Optional ext_maps.pak not found at $mapPack; building APK without bundled extension maps."
    }
}

$android = Join-Path $root 'client\android'
$gradle = Join-Path $android 'gradlew.bat'
$vcpkgBaseline = (Get-Content -LiteralPath (Join-Path $root 'client\vcpkg-configuration.json') -Raw -Encoding UTF8 |
    ConvertFrom-Json).'default-registry'.baseline
$vcpkgInfo = Resolve-PvzVcpkgRoot -RepoRoot $root -RequireGit
if (-not $vcpkgInfo) {
    throw 'Set ANDROID_VCPKG_ROOT to the Android vcpkg Git checkout or put it in local/vcpkg. See README.md.'
}
$androidVcpkg = $vcpkgInfo.Path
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

$gradleArgs = @()
if ($NativeOnly) {
    $gradleArgs += ':app:downloadSdl3Java'
    $gradleArgs += ':app:externalNativeBuildRelease'
} else {
    $gradleArgs += ':app:assembleRelease'
    $gradleArgs += '--init-script'
    $gradleArgs += (Join-Path $PSScriptRoot 'Bundle-AndroidAssets.init.gradle')
}
if ($KeepDaemon) {
    $gradleArgs += '--build-cache'
} else {
    $gradleArgs += '--no-daemon'
    $gradleArgs += '--no-configuration-cache'
}
if ($MaxWorkers -gt 0) {
    $gradleArgs += "--max-workers=$MaxWorkers"
}
$gradleArgs += '-PusePrebuiltLibs=false'
if (-not $NativeOnly) {
    $gradleArgs += "-PpvzGameResources=$resourceDir"
    if ($IncludeHdTextures) {
        $gradleArgs += '-PpvzIncludeHdTextures=true'
    }
}
if ($ForceVcpkgInstall) {
    $gradleArgs += '-PpvzForceVcpkgInstall=true'
}
if ($NoSccache) {
    $gradleArgs += '-PpvzNoSccache=true'
}

$cmakeArgList = [Collections.Generic.List[string]]::new()
if ($CmakeArgs -and $CmakeArgs.Trim()) {
    foreach ($item in ($CmakeArgs -split ',')) {
        $trimmed = $item.Trim()
        if ($trimmed) { $cmakeArgList.Add($trimmed) }
    }
}
if ($DisableLto -and -not ($cmakeArgList | Where-Object { $_ -like '-DPVZ_ENABLE_LTO=*' })) {
    $cmakeArgList.Add('-DPVZ_ENABLE_LTO=OFF')
}
if ($cmakeArgList.Count -gt 0) {
    $gradleArgs += "-PcmakeArgs=$($cmakeArgList -join ',')"
}

$sccacheExe = Find-PvzSccache -NoSccache:$NoSccache
$previousVcpkg = $env:VCPKG_ROOT
$previousReleaseVersion = $env:PVZ_RELAY_RELEASE_VERSION
$previousRustcWrapper = $env:RUSTC_WRAPPER
$previousAndroidRustFlags = $env:CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS
$previousSccacheExe = $env:PVZ_SCCACHE_EXECUTABLE
$previousNoSccache = $env:PVZ_NO_SCCACHE
Push-Location -LiteralPath $android
try {
    $env:VCPKG_ROOT = $androidVcpkg
    $env:PVZ_RELAY_RELEASE_VERSION = $releaseVersion
    if ($NoSccache) {
        $env:PVZ_NO_SCCACHE = '1'
    } elseif ($sccacheExe) {
        $env:RUSTC_WRAPPER = $sccacheExe
        $env:PVZ_SCCACHE_EXECUTABLE = $sccacheExe
        if ($root -notmatch '\s') {
            $env:CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS = Add-PvzRustFlags `
                -Existing $env:CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS `
                -Additions @("--remap-path-prefix=$root=.")
        }
        Write-Host "[pvz-build] sccache enabled for Android Rust & NDK C++: $sccacheExe"
    }
    & $gradle @gradleArgs
    if ($LASTEXITCODE -ne 0) {
        throw "Android build failed with exit code $LASTEXITCODE."
    }
} finally {
    $env:VCPKG_ROOT = $previousVcpkg
    $env:PVZ_RELAY_RELEASE_VERSION = $previousReleaseVersion
    $env:RUSTC_WRAPPER = $previousRustcWrapper
    $env:CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS = $previousAndroidRustFlags
    $env:PVZ_SCCACHE_EXECUTABLE = $previousSccacheExe
    $env:PVZ_NO_SCCACHE = $previousNoSccache
    Pop-Location
}

if ($NativeOnly) {
    $cxxObjRoot = Join-Path $android 'app\build\intermediates\cxx\Release'
    $libMain = Get-ChildItem -LiteralPath $cxxObjRoot -Recurse -File -Filter 'libmain.so' -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
    if (-not $libMain -or $libMain.Length -eq 0) {
        throw "Native-only Android build succeeded but libmain.so was not found under $cxxObjRoot"
    }
    Write-Host ("Android native library: {0} ({1:N2} MB)" -f $libMain.FullName, ($libMain.Length / 1MB))
    return
}

$apk = & (Join-Path $PSScriptRoot 'Get-ReleaseApk.ps1') -Android $android -ResourceDir $resourceDir
Add-Type -AssemblyName System.IO.Compression.FileSystem
$package = [IO.Compression.ZipFile]::OpenRead($apk)
try {
    $asset = $package.GetEntry('assets/pvz-game-resources.zip')
    if ($null -eq $asset -or $asset.Length -eq 0) {
        throw "The Android APK is missing its bundled game resources: $apk"
    }
    if ($zombieFile) {
        $bundledZombie = $package.GetEntry('assets/ext_zombies.pak')
        if ($null -eq $bundledZombie -or $bundledZombie.Length -ne $zombieFile.Length) {
            throw "The Android APK is missing or has an incomplete assets/ext_zombies.pak: $apk"
        }
        Write-Host "Verified APK assets/ext_zombies.pak ($($bundledZombie.Length) bytes)."
    }
    if ($mapFile) {
        $bundledMap = $package.GetEntry('assets/ext_maps.pak')
        if ($null -eq $bundledMap -or $bundledMap.Length -ne $mapFile.Length) {
            throw "The Android APK is missing or has an incomplete assets/ext_maps.pak: $apk"
        }
        Write-Host "Verified APK assets/ext_maps.pak ($($bundledMap.Length) bytes)."
    }
    foreach ($name in @('main_menu_relay_grave', 'draft_panel_frame', 'draft_stat_panel_ally', 'draft_stat_panel_zombie', 'plant_card_bg', 'hex_card_silver',
            'hex_card_gold', 'hex_card_prismatic', 'hex_card_amplified', 'hex_card_pact', 'hex_pollution_tray',
            'ui_weather_hud_icons', 'btn_refresh_normal', 'btn_refresh_amplified', 'btn_refresh_pact', 'fx_star_sparkle',
            'hud_tomb_dock', 'hud_stage_clear_tomb', 'hud_tomb_tab', 'hud_tomb_capsule', 'hud_tomb_crest', 'hud_tomb_panel', 'hud_rush_medallion',
            'plant_detail_panel', 'plant_info_badge',
            'chat_hud_frame_9slice', 'chat_hud_icons', 'chat_pill_9slice',
            'shop_hex_slot', 'shop_hex_pack_1', 'shop_hex_pack_10', 'shop_hex_warehouse',
            'ui_hex_dock_9slice', 'ui_hex_slot_lock',
            'ui_hex_tier_silver', 'ui_hex_tier_gold', 'ui_hex_tier_prismatic')) {
        $ui = $package.GetEntry("assets/ui/$name.png")
        if ($null -eq $ui -or $ui.Length -eq 0) {
            throw "The Android APK is missing UI asset: assets/ui/$name.png"
        }
    }
    foreach ($name in @('vfx_aurora_ribbon', 'vfx_lilypad_ripple_arc', 'vfx_rain_splash_ripple_sheet', 'vfx_snowflakes_sheet_3x3', 'vfx_umbrella_dome_shield', 'vfx_weather_frost')) {
        $vfx = $package.GetEntry("assets/vfx/$name.png")
        if ($null -eq $vfx -or $vfx.Length -eq 0) {
            throw "The Android APK is missing VFX asset: assets/vfx/$name.png"
        }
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
Write-Host "Android APK: $outputApk"
