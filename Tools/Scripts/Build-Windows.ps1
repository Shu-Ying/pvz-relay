[CmdletBinding()]
param(
    [ValidateSet('Debug', 'Release')]
    [string]$Configuration = 'Release',
    [string]$OutputDirectory,
    [string]$BuildDirectory,
    [int]$ParallelJobs = 0,
    [switch]$ClientOnly,
    [switch]$UsePreparedResources,
    [switch]$ForceVcpkgInstall,
    [switch]$NoSccache
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'Vcpkg-CacheHelper.ps1')
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
$releaseVersion = (Get-Content -LiteralPath (Join-Path $root 'VERSION') -Raw -Encoding UTF8).Trim()
if (-not $UsePreparedResources) { & (Join-Path $PSScriptRoot 'Update-ChineseAssets.ps1') }
$source = Join-Path $root 'client'
$build = if ($BuildDirectory) { [IO.Path]::GetFullPath($BuildDirectory) } else { Join-Path $root 'build\windows' }
$outputDir = if ($OutputDirectory) { [IO.Path]::GetFullPath($OutputDirectory) } else { Join-Path $build $Configuration }
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (-not (Test-Path -LiteralPath $vswhere -PathType Leaf)) {
    throw 'Visual Studio Installer with vswhere is required.'
}

$visualStudioVersions = @(
    @{ Range = '[18.0,19.0)'; Generator = 'Visual Studio 18 2026' }
    @{ Range = '[17.0,18.0)'; Generator = 'Visual Studio 17 2022' }
)
$cache = Join-Path $build 'CMakeCache.txt'
$cachedGenerator = if (Test-Path -LiteralPath $cache -PathType Leaf) {
    $entry = Select-String -LiteralPath $cache -Pattern '^CMAKE_GENERATOR:INTERNAL=(.+)$' | Select-Object -First 1
    if ($entry) { $entry.Matches[0].Groups[1].Value }
}
if ($cachedGenerator) {
    $visualStudioVersions = $visualStudioVersions | Where-Object { $_.Generator -eq $cachedGenerator }
}

$vs = $null
foreach ($version in $visualStudioVersions) {
    $vs = & $vswhere -latest -version $version.Range -products '*' `
        -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 Microsoft.VisualStudio.Component.VC.CMake.Project `
        -property installationPath
    if ($vs) {
        $generator = $version.Generator
        break
    }
}
if (-not $vs) {
    if ($cachedGenerator) {
        throw "The CMake cache in '$build' uses '$cachedGenerator', which is unavailable or unsupported. Move that build directory aside and rerun the script."
    }
    throw 'Install the Desktop development with C++ workload in Visual Studio 2022 or 2026.'
}

$cmake = Join-Path $vs 'Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe'
$vcpkgInfo = Resolve-PvzVcpkgRoot -RepoRoot $root -VsInstallPath $vs
if (-not $vcpkgInfo) {
    throw 'Install the Visual Studio vcpkg component or set VCPKG_ROOT.'
}
$vcpkg = $vcpkgInfo.Path
$toolchain = $vcpkgInfo.Toolchain
if (-not (Test-Path -LiteralPath (Join-Path $source 'CMakeLists.txt') -PathType Leaf)) {
    throw "PvZ-Portable source is missing from $source"
}

$triplet = 'x64-windows-static'
$msvcToolchainId = Get-PvzMsvcToolchainId -VsInstallPath $vs
$sharedVcpkg = Resolve-PvzSharedVcpkgInstalled -ClientDir $source -Triplet $triplet -ToolchainId $msvcToolchainId -ForceVcpkgInstall:$ForceVcpkgInstall
$cmakeExtraVcpkgArgs = @()
if ($sharedVcpkg.Hit) {
    $manifestInstall = 'OFF'
    $vcpkgInstalledDir = $sharedVcpkg.SharedDir
    $cmakeExtraVcpkgArgs = @("-DVCPKG_INSTALLED_DIR=$($vcpkgInstalledDir.Replace('\', '/'))")
    Write-Host "[pvz-build] Using shared read-only vcpkg_installed: $vcpkgInstalledDir ($triplet, sha256=$($sharedVcpkg.Fingerprint.Substring(0, 12)))"
} else {
    if ($sharedVcpkg.SharedDir) {
        Write-Host "[pvz-build] Shared vcpkg_installed ($($sharedVcpkg.SharedDir)) missed for $triplet ($($sharedVcpkg.Reason)); falling back to local build/windows/vcpkg_installed. Run Tools/Scripts/Setup-BuildCache.ps1 -RefreshSharedInstalled to refresh."
    }
    $vcpkgInstalledDir = Join-Path $build 'vcpkg_installed'
    $cmakeExtraVcpkgArgs = @("-DVCPKG_INSTALLED_DIR=$($vcpkgInstalledDir.Replace('\', '/'))")
    $vcpkgManifestInfo = Join-Path $vcpkgInstalledDir 'vcpkg\manifest-info.json'
    $vcpkgTripletDir = Join-Path $vcpkgInstalledDir $triplet
    $manifestInstall = 'ON'
    if (-not $ForceVcpkgInstall -and (Test-Path -LiteralPath $vcpkgManifestInfo -PathType Leaf) -and (Test-Path -LiteralPath $vcpkgTripletDir -PathType Container)) {
        $vcpkgManifestTime = (Get-Item -LiteralPath (Join-Path $source 'vcpkg.json')).LastWriteTimeUtc
        $vcpkgConfigPath = Join-Path $source 'vcpkg-configuration.json'
        if (Test-Path -LiteralPath $vcpkgConfigPath -PathType Leaf) {
            $vcpkgConfigTime = (Get-Item -LiteralPath $vcpkgConfigPath).LastWriteTimeUtc
            if ($vcpkgConfigTime -gt $vcpkgManifestTime) { $vcpkgManifestTime = $vcpkgConfigTime }
        }
        $installedTime = (Get-Item -LiteralPath $vcpkgManifestInfo).LastWriteTimeUtc
        if ($installedTime -ge $vcpkgManifestTime) {
            $manifestInstall = 'OFF'
            Write-Host "Using existing vcpkg dependencies in $vcpkgInstalledDir (pass -ForceVcpkgInstall to reinstall)."
        }
    }
    if ($manifestInstall -eq 'ON' -and -not $vcpkgInfo.HasGit) {
        throw "vcpkg checkout '$vcpkg' has no .git directory, which is required for builtin registry installation. Set VCPKG_ROOT/ANDROID_VCPKG_ROOT to a standalone vcpkg Git checkout or run Tools/Scripts/Setup-BuildCache.ps1."
    }
}

# MSVC Release enables /GL (LTCG) and uses the Visual Studio MSBuild generator, both of
# which are incompatible with CMAKE_*_COMPILER_LAUNCHER / sccache. Enable sccache for Rust only.
$sccacheExe = Find-PvzSccache -NoSccache:$NoSccache
$previousRustcWrapper = $env:RUSTC_WRAPPER
$previousWinRustFlagsForBuild = $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS
try {
    if ($sccacheExe) {
        $env:RUSTC_WRAPPER = $sccacheExe
        if ($root -notmatch '\s') {
            $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = Add-PvzRustFlags `
                -Existing $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS `
                -Additions @("--remap-path-prefix=$root=.")
        }
        Write-Host "[pvz-build] Rust sccache enabled: $sccacheExe"
    }

    Write-Host "Using $generator ($vs)"
    & $cmake -S $source -B $build -G $generator -A x64 `
        "-DCMAKE_TOOLCHAIN_FILE=$toolchain" "-DVCPKG_TARGET_TRIPLET=$triplet" '-DCONSOLE=OFF' `
        "-DVCPKG_MANIFEST_INSTALL:BOOL=$manifestInstall" @cmakeExtraVcpkgArgs `
        '-DPVZ_RELAY_RELEASE_VERSION:STRING='
    if ($LASTEXITCODE -ne 0) {
        throw "CMake configure failed with exit code $LASTEXITCODE"
    }
    if ($UsePreparedResources) {
        $expectedVersion = '#define PVZP_VERSION "{0}"' -f $releaseVersion
        if ((Get-Content -LiteralPath (Join-Path $build 'ProjectVersion.h')) -cnotcontains $expectedVersion) {
            throw "Windows client version does not match $releaseVersion."
        }
    }

    $buildOptions = @()
    if ($OutputDirectory) {
        $buildOptions = @('--', "/p:OutDir=$outputDir\")
    }
    $parallel = @('--parallel')
    if ($ParallelJobs -gt 0) { $parallel += $ParallelJobs }
    & $cmake --build $build --config $Configuration @parallel @buildOptions
    if ($LASTEXITCODE -ne 0) {
        throw "CMake build failed with exit code $LASTEXITCODE"
    }

    $cargo = (Get-Command cargo -ErrorAction Stop).Source
    $manifest = Join-Path $root 'server\Cargo.toml'
    $relayTarget = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'server\target' }
    $windowsTarget = 'x86_64-pc-windows-msvc'
    $prototypeArgs = @()
    $prototypeDir = Join-Path $relayTarget 'release'
    if ($UsePreparedResources) {
        $prototypeArgs = @('--target', $windowsTarget)
        $prototypeDir = Join-Path $relayTarget "$windowsTarget\release"
    }
    & $cargo build --locked --release --bin pvz-relay-prototype --manifest-path $manifest --target-dir $relayTarget @prototypeArgs
    if ($LASTEXITCODE -ne 0) {
        throw "Rust LAN room service build failed with exit code $LASTEXITCODE"
    }
    Copy-Item -LiteralPath (Join-Path $prototypeDir 'pvz-relay-prototype.exe') -Destination $outputDir -Force
} finally {
    $env:RUSTC_WRAPPER = $previousRustcWrapper
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = $previousWinRustFlagsForBuild
}
$modImages = Join-Path $outputDir 'mod_assets\images'
New-Item -ItemType Directory -Path $modImages -Force | Out-Null
$modSrcDir = Join-Path $root 'assets\mod_assets\images'
if (-not (Test-Path -LiteralPath $modSrcDir -PathType Container)) {
    $modSrcDir = Join-Path $root 'client\assets\mod_assets\images'
}
foreach ($name in @('driftwood.png', 'driftwood_splinters.png')) {
    Copy-Item -LiteralPath (Join-Path $modSrcDir $name) -Destination $modImages -Force
}
$bushImages = Join-Path $outputDir 'assets\widescreen_bush'
New-Item -ItemType Directory -Path $bushImages -Force | Out-Null
$bushSrcDir = Join-Path $root 'assets\widescreen_bush'
if (-not (Test-Path -LiteralPath $bushSrcDir -PathType Container)) {
    $bushSrcDir = Join-Path $root 'client\assets\widescreen_bush'
}
$requiredBushAssets = @(
    'bush_cover.png', 'bush_cover_night.png',
    'bush_base.png', 'b3_1.png', 'b3_2.png', 'b3_3.png', 'b3_4.png', 'b3_5.png', 'b3_6.png', 'b3_7.png',
    'b4_1.png', 'b4_2.png', 'b4_3.png', 'leaf.png',
    'nbush_base.png', 'nb3_1.png', 'nb3_2.png', 'nb3_3.png', 'nb3_4.png', 'nb3_5.png', 'nb3_6.png', 'nb3_7.png',
    'nb4_1.png', 'nb4_2.png', 'nb4_3.png', 'nleaf.png'
)
foreach ($name in $requiredBushAssets) {
    $src = Join-Path $bushSrcDir $name
    if (-not (Test-Path -LiteralPath $src -PathType Leaf)) {
        throw "Missing widescreen bush asset: $src"
    }
    Copy-Item -LiteralPath $src -Destination $bushImages -Force
}
$uiImages = Join-Path $outputDir 'assets\ui'
New-Item -ItemType Directory -Path $uiImages -Force | Out-Null
$uiSrcDir = Join-Path $root 'assets\ui'
if (-not (Test-Path -LiteralPath $uiSrcDir -PathType Container)) {
    $uiSrcDir = Join-Path $root 'client\assets\ui'
}
$requiredUiAssets = @(
    'main_menu_relay_grave.png',
    'draft_panel_frame.png',
    'draft_stat_panel_ally.png',
    'draft_stat_panel_zombie.png',
    'plant_card_bg.png',
    'hex_card_silver.png',
    'hex_card_gold.png',
    'hex_card_prismatic.png',
    'hex_card_amplified.png',
    'hex_card_pact.png',
    'hex_pollution_tray.png',
    'ui_weather_hud_icons.png', 'btn_refresh_normal.png',
    'btn_refresh_amplified.png',
    'btn_refresh_pact.png',
    'hud_stage_clear_tomb.png', 'hud_tomb_tab.png',
    'hud_tomb_dock.png',
    'hud_tomb_capsule.png',
    'hud_tomb_crest.png',
    'hud_tomb_panel.png',
    'hud_rush_medallion.png',
    'fx_star_sparkle.png',
    'plant_detail_panel.png',
    'plant_info_badge.png',
    'chat_hud_frame_9slice.png',
    'chat_hud_icons.png',
    'chat_pill_9slice.png',
    'shop_hex_slot.png',
    'shop_hex_pack_1.png',
    'shop_hex_pack_10.png',
    'shop_hex_warehouse.png',
    'ui_hex_dock_9slice.png',
    'ui_hex_slot_lock.png',
    'ui_hex_tier_silver.png',
    'ui_hex_tier_gold.png',
    'ui_hex_tier_prismatic.png'
)
$uiFont = Join-Path $root 'local\zh-CN\data\zh-CN-font.ttf'
if (Test-Path -LiteralPath $uiFont -PathType Leaf) {
    Copy-Item -LiteralPath $uiFont -Destination $uiImages -Force
}
foreach ($name in $requiredUiAssets) {
    $src = Join-Path $uiSrcDir $name
    if (-not (Test-Path -LiteralPath $src -PathType Leaf)) {
        throw "Missing UI asset: $src"
    }
    Copy-Item -LiteralPath $src -Destination $uiImages -Force
}
$vfxImages = Join-Path $outputDir 'assets\vfx'
New-Item -ItemType Directory -Path $vfxImages -Force | Out-Null
$vfxSrcDir = Join-Path $root 'assets\vfx'
if (-not (Test-Path -LiteralPath $vfxSrcDir -PathType Container)) {
    $vfxSrcDir = Join-Path $root 'client\assets\vfx'
}
$requiredVfxAssets = @(
    'vfx_aurora_ribbon.png',
    'vfx_lilypad_ripple_arc.png',
    'vfx_rain_splash_ripple_sheet.png',
    'vfx_snowflakes_sheet_3x3.png', 'vfx_umbrella_dome_shield.png', 'vfx_weather_frost.png'
)
foreach ($name in $requiredVfxAssets) {
    $src = Join-Path $vfxSrcDir $name
    if (-not (Test-Path -LiteralPath $src -PathType Leaf)) {
        throw "Missing VFX asset: $src"
    }
    Copy-Item -LiteralPath $src -Destination $vfxImages -Force
}

if ($Configuration -eq 'Release') {
    if (-not $UsePreparedResources) {
        $plantPack = Join-Path $root 'local\zh-CN\ext_plants.pak'
        if (Test-Path -LiteralPath $plantPack -PathType Leaf) {
            Copy-Item -LiteralPath $plantPack -Destination $outputDir -Force
        }
        $zombiePack = Join-Path $root 'local\zh-CN\ext_zombies.pak'
        if (Test-Path -LiteralPath $zombiePack -PathType Leaf) {
            Copy-Item -LiteralPath $zombiePack -Destination $outputDir -Force
        }
        $mapPack = Join-Path $root 'local\zh-CN\ext_maps.pak'
        if (Test-Path -LiteralPath $mapPack -PathType Leaf) {
            Copy-Item -LiteralPath $mapPack -Destination $outputDir -Force
        }
    }
    Copy-Item -LiteralPath (Join-Path $root 'server\game_config.json') -Destination $outputDir -Force
}
if ($Configuration -eq 'Release' -and !$ClientOnly) {
    Copy-Item -LiteralPath (Join-Path $root 'deploy\chat-words.txt') -Destination $outputDir -Force
    $previousRustFlags = $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS
    $previousReleaseVersion = $env:PVZ_RELAY_RELEASE_VERSION
    $previousServerRustcWrapper = $env:RUSTC_WRAPPER
    try {
        $serverFlags = @('-C target-feature=+crt-static')
        if ($sccacheExe) {
            $env:RUSTC_WRAPPER = $sccacheExe
            if ($root -notmatch '\s') { $serverFlags += "--remap-path-prefix=$root=." }
        }
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = Add-PvzRustFlags -Existing $previousRustFlags -Additions $serverFlags
        $env:PVZ_RELAY_RELEASE_VERSION = $releaseVersion
        & $cargo build --locked --release --features online-server --bin pvz-relay-server `
            --manifest-path $manifest --target $windowsTarget --target-dir $relayTarget
        if ($LASTEXITCODE -ne 0) {
            throw "Rust hosted relay build failed with exit code $LASTEXITCODE"
        }
    } finally {
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = $previousRustFlags
        $env:PVZ_RELAY_RELEASE_VERSION = $previousReleaseVersion
        $env:RUSTC_WRAPPER = $previousServerRustcWrapper
    }
    Copy-Item -LiteralPath (Join-Path $relayTarget "$windowsTarget\release\pvz-relay-server.exe") -Destination $outputDir -Force
}

Write-Output (Join-Path $outputDir 'pvz-portable.exe')
