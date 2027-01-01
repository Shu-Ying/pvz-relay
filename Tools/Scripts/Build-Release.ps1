[CmdletBinding(DefaultParameterSetName = 'All')]
param(
    [Parameter(Mandatory, ParameterSetName = 'ResourcesOnly')][switch]$ResourcesOnly,
    [Parameter(Mandatory, ParameterSetName = 'WindowsOnly')][switch]$WindowsOnly,
    [Parameter(Mandatory, ParameterSetName = 'Runner')][string]$PreparedResources,
    [Parameter(Mandatory, ParameterSetName = 'Runner')][string]$StagingDirectory,
    [Parameter(Mandatory, ParameterSetName = 'Runner')][string]$NativeBuildRoot,
    [Parameter(Mandatory, ParameterSetName = 'Runner')][string]$Python,
    [switch]$IncludeHdTextures
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
$version = (Get-Content -LiteralPath (Join-Path $root 'VERSION') -Raw -Encoding UTF8).Trim()
if ($version -cnotmatch '\A[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?\z') {
    throw 'VERSION must contain a single release version, for example 1.0.2 or 1.0.2-rc.1.'
}

$runnerBuild = $PSCmdlet.ParameterSetName -eq 'Runner'
$buildLinuxServer = $PSCmdlet.ParameterSetName -eq 'All'
$bundleHdTextures = $IncludeHdTextures -or (-not $runnerBuild -and -not $PSBoundParameters.ContainsKey('IncludeHdTextures'))
$resourceDir = if ($runnerBuild) { $PreparedResources } else { Join-Path $root 'local\zh-CN' }
if (-not $runnerBuild) { & (Join-Path $PSScriptRoot 'Update-ChineseAssets.ps1') -ResourceDir $resourceDir }
$requiredResources = @('main.pak', 'properties/default.xml', 'properties/LawnStrings.txt', 'properties/pvz-portable.xml', 'data/zh-CN-font.ttf')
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

$hdGradleOption = @()
if ($bundleHdTextures) {
    $hdPak = Join-Path $resourceDir 'hd.pak'
    if (-not (Test-Path -LiteralPath $hdPak -PathType Leaf) -or (Get-Item -LiteralPath $hdPak).Length -eq 0) {
        throw "Missing or empty HD resource pack: $hdPak"
    }
    $windowsResources += $hdPak
    $resourceFiles += Get-Item -LiteralPath $hdPak
    $hdGradleOption = @('-PpvzIncludeHdTextures=true')
}

$plantFile = $null
$plantPack = Join-Path $resourceDir 'ext_plants.pak'
if (Test-Path -LiteralPath $plantPack -PathType Leaf) {
    $plantFile = Get-Item -LiteralPath $plantPack
    if ($plantFile.Length -eq 0) { throw "Empty plant pack: $plantPack" }
    $windowsResources += $plantPack
}

$zombieFile = $null
$zombiePack = Join-Path $resourceDir 'ext_zombies.pak'
if (Test-Path -LiteralPath $zombiePack -PathType Leaf) {
    $candidateZombie = Get-Item -LiteralPath $zombiePack
    if ($candidateZombie.Length -gt 0) {
        $zombieFile = $candidateZombie
        $windowsResources += $zombiePack
        Write-Host "Optional ext_zombies.pak detected: $zombiePack ($($zombieFile.Length) bytes) - including in release packages."
    } else {
        Write-Host "Optional ext_zombies.pak is empty ($zombiePack); skipping."
    }
} else {
    Write-Host "Optional ext_zombies.pak not found at $zombiePack; continuing release build without extension zombies."
}

$mapFile = $null
$mapPack = Join-Path $resourceDir 'ext_maps.pak'
if (Test-Path -LiteralPath $mapPack -PathType Leaf) {
    $candidateMap = Get-Item -LiteralPath $mapPack
    if ($candidateMap.Length -gt 0) {
        $mapFile = $candidateMap
        $windowsResources += $mapPack
        Write-Host "Optional ext_maps.pak detected: $mapPack ($($mapFile.Length) bytes) - including in release packages."
    } else {
        Write-Host "Optional ext_maps.pak is empty ($mapPack); skipping."
    }
} else {
    Write-Host "Optional ext_maps.pak not found at $mapPack; continuing release build without extension maps."
}

$release = if ($runnerBuild) { $StagingDirectory } else { Join-Path $root 'release' }
$resourcesName = "zh-CN-$version.zip"
$resourcesZip = Join-Path $release $resourcesName

Add-Type -AssemblyName System.IO.Compression.FileSystem
function Assert-BundledResources($archive, $packageName, [switch]$WindowsPackage) {
    $entries = [Collections.Generic.Dictionary[string, long]]::new([StringComparer]::Ordinal)
    foreach ($entry in $archive.Entries) {
        $entries[$entry.FullName.Replace('\', '/')] = $entry.Length
    }
    if ($WindowsPackage -and $plantFile -and $entries['ext_plants.pak'] -ne $plantFile.Length) {
        throw "$packageName is missing or has an incomplete ext_plants.pak"
    }
    if ($WindowsPackage -and $zombieFile -and $entries['ext_zombies.pak'] -ne $zombieFile.Length) {
        throw "$packageName is missing or has an incomplete ext_zombies.pak"
    }
    if ($WindowsPackage -and $mapFile -and $entries['ext_maps.pak'] -ne $mapFile.Length) {
        throw "$packageName is missing or has an incomplete ext_maps.pak"
    }
    foreach ($file in $resourceFiles) {
        $relativePath = $file.FullName.Substring($resourceDir.Length + 1).Replace('\', '/')
        if (-not $entries.ContainsKey($relativePath) -or $entries[$relativePath] -ne $file.Length) {
            throw "$packageName is missing or has an incomplete resource: $relativePath"
        }
    }
}

New-Item -ItemType Directory -Path $release -Force | Out-Null
if (-not $WindowsOnly -and -not $runnerBuild) {
    $temporaryResourcesZip = Join-Path $release ('.resources-' + [Guid]::NewGuid().ToString('N') + '.zip')
    try {
        Compress-Archive -LiteralPath $windowsResources -DestinationPath $temporaryResourcesZip
        $resourcesArchive = [IO.Compression.ZipFile]::OpenRead($temporaryResourcesZip)
        try {
            Assert-BundledResources $resourcesArchive $resourcesName -WindowsPackage
        } finally {
            $resourcesArchive.Dispose()
        }
        Move-Item -LiteralPath $temporaryResourcesZip -Destination $resourcesZip -Force
    } finally {
        if (Test-Path -LiteralPath $temporaryResourcesZip -PathType Leaf) {
            Remove-Item -LiteralPath $temporaryResourcesZip
        }
    }
    Write-Output $resourcesZip
}

if ($ResourcesOnly) { return }

if (-not $WindowsOnly) {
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

    $androidTarget = 'aarch64-linux-android'
    $rustTargets = & rustup target list --installed
    if ($LASTEXITCODE -ne 0) {
        throw 'Could not read the installed Rust targets.'
    }
    foreach ($target in @('x86_64-pc-windows-msvc', $androidTarget)) {
        if ($rustTargets -notcontains $target) {
            throw "Install the Rust target with: rustup target add $target"
        }
    }
}

if ($buildLinuxServer) {
    $linuxServer = & (Join-Path $PSScriptRoot 'Build-Linux-Server.ps1')
    $linuxServerName = "pvz-relay-server-linux-x64-$version"
}

$windowsBuild = if ($runnerBuild) { Join-Path $NativeBuildRoot 'windows' } else { Join-Path $root 'build\windows' }
$windows = Join-Path $windowsBuild 'Release'
$windowsOptions = @{}
if ($runnerBuild) { $windowsOptions = @{ BuildDirectory = $windowsBuild; ParallelJobs = 2; UsePreparedResources = $true } }
& (Join-Path $PSScriptRoot 'Build-Windows.ps1') -Configuration Release @windowsOptions

if (-not $WindowsOnly) {
    $windowsVcpkg = $env:VCPKG_ROOT
    $previousReleaseVersion = $env:PVZ_RELAY_RELEASE_VERSION
    Push-Location -LiteralPath $android
    try {
        $env:VCPKG_ROOT = $androidVcpkg
        $env:PVZ_RELAY_RELEASE_VERSION = $version
        $runnerGradleOptions = @()
        if ($runnerBuild) {
            $runnerGradleOptions = @('--init-script', (Join-Path $PSScriptRoot 'release-android.init.gradle'),
                "-PpvzNativeBuildRoot=$NativeBuildRoot", '--build-cache',
                '-PcmakeArgs=-DCMAKE_JOB_POOLS=pvz=2,-DCMAKE_JOB_POOL_COMPILE=pvz,-DCMAKE_JOB_POOL_LINK=pvz')
        }
        & $gradle ':app:assembleRelease' '--max-workers=2' '--no-daemon' '--no-configuration-cache' `
            '--init-script' (Join-Path $PSScriptRoot 'Bundle-AndroidAssets.init.gradle') `
            '-PusePrebuiltLibs=false' "-PpvzGameResources=$resourceDir" @hdGradleOption @runnerGradleOptions
        if ($LASTEXITCODE -ne 0) {
            throw "Android build failed with exit code $LASTEXITCODE."
        }
    } finally {
        $env:VCPKG_ROOT = $windowsVcpkg
        $env:PVZ_RELAY_RELEASE_VERSION = $previousReleaseVersion
        Pop-Location
    }
}

$server = Join-Path $windows 'pvz-relay-server.exe'
$chatWords = Join-Path $windows 'chat-words.txt'
$windowsFiles = @(
    (Join-Path $windows 'pvz-portable.exe')
    (Join-Path $windows 'pvz-relay-prototype.exe')
    (Join-Path $windows 'game_config.json')
)
foreach ($file in ($windowsFiles + @($server, $chatWords))) {
    if (-not (Test-Path -LiteralPath $file -PathType Leaf) -or (Get-Item -LiteralPath $file).Length -eq 0) {
        throw "Expected build output is missing or empty: $file"
    }
}

$windowsFiles += @(Get-ChildItem -LiteralPath $windows -Filter '*.dll' -File | ForEach-Object { $_.FullName })
$windowsFiles += @(
    (Join-Path $root 'LICENSE')
    (Join-Path $root 'COPYING')
)
$windowsModAssets = Join-Path $windows 'mod_assets'
$windowsBushAssets = Join-Path $windows 'assets'
$windowsName = "pvz-windows-$version.zip"
$serverName = "pvz-relay-server-windows-x64-$version.exe"
if ($runnerBuild) {
    $windowsName = 'pvz-relay-windows-x64-full.zip'
    $serverName = 'pvz-relay-server-windows-x64.exe'
    # Keep the client framework and vcpkg dependency notices from the published ZIP.
    $licenses = New-Item -ItemType Directory -Path (Join-Path $release 'LICENSES')
    Copy-Item -LiteralPath (Join-Path $root 'client/src/SexyAppFramework/LICENSE') `
        -Destination (Join-Path $licenses.FullName 'SexyAppFramework.txt')
    $windowsVcpkgInstalled = Join-Path $windowsBuild 'vcpkg_installed'
    $windowsCache = Join-Path $windowsBuild 'CMakeCache.txt'
    if (Test-Path -LiteralPath $windowsCache -PathType Leaf) {
        $vcpkgHit = Select-String -LiteralPath $windowsCache -Pattern '^VCPKG_INSTALLED_DIR:PATH=(.+)$' | Select-Object -First 1
        if ($vcpkgHit) { $windowsVcpkgInstalled = $vcpkgHit.Matches[0].Groups[1].Value }
    }
    foreach ($package in (Get-ChildItem (Join-Path $windowsVcpkgInstalled 'x64-windows-static/share') -Directory)) {
        $copyright = Join-Path $package.FullName 'copyright'
        if (Test-Path -LiteralPath $copyright -PathType Leaf) {
            Copy-Item -LiteralPath $copyright -Destination (Join-Path $licenses.FullName "$($package.Name).txt")
        }
    }
    $windowsFiles += $licenses.FullName
    $windowsModAssets = Join-Path $release 'mod_assets'
    $repoModAssets = Join-Path $root 'mod_assets'
    if (Test-Path -LiteralPath $repoModAssets -PathType Container) {
        Copy-Item -LiteralPath $repoModAssets -Destination $windowsModAssets -Recurse
    }
    $images = New-Item -ItemType Directory -Path (Join-Path $windowsModAssets 'images') -Force
    $modSrcDir = Join-Path $root 'assets/mod_assets/images'
    if (-not (Test-Path -LiteralPath $modSrcDir -PathType Container)) {
        $modSrcDir = Join-Path $root 'client/assets/mod_assets/images'
    }
    Copy-Item -Path (Join-Path $modSrcDir '*.png') -Destination $images.FullName
    $locales = New-Item -ItemType Directory -Path (Join-Path $windowsModAssets 'locales') -Force
    $locale = Join-Path $locales.FullName 'zh-CN.json'
    if (-not (Test-Path -LiteralPath $locale -PathType Leaf)) {
        Copy-Item -LiteralPath (Join-Path $root 'config/relay-zh-CN.json') -Destination $locale
    }
    $windowsBushAssets = Join-Path $release 'assets'
    $bushDest = New-Item -ItemType Directory -Path (Join-Path $windowsBushAssets 'widescreen_bush') -Force
    $bushSrcDir = Join-Path $root 'assets/widescreen_bush'
    if (-not (Test-Path -LiteralPath $bushSrcDir -PathType Container)) {
        $bushSrcDir = Join-Path $root 'client/assets/widescreen_bush'
    }
    Copy-Item -Path (Join-Path $bushSrcDir '*.png') -Destination $bushDest.FullName -Force
    $uiDest = New-Item -ItemType Directory -Path (Join-Path $windowsBushAssets 'ui') -Force
    $uiSrcDir = Join-Path $root 'assets/ui'
    if (-not (Test-Path -LiteralPath $uiSrcDir -PathType Container)) {
        $uiSrcDir = Join-Path $root 'client/assets/ui'
    }
    Copy-Item -Path (Join-Path $uiSrcDir '*.png') -Destination $uiDest.FullName -Force
    $vfxDest = New-Item -ItemType Directory -Path (Join-Path $windowsBushAssets 'vfx') -Force
    $vfxSrcDir = Join-Path $root 'assets/vfx'
    if (-not (Test-Path -LiteralPath $vfxSrcDir -PathType Container)) {
        $vfxSrcDir = Join-Path $root 'client/assets/vfx'
    }
    Copy-Item -Path (Join-Path $vfxSrcDir '*.png') -Destination $vfxDest.FullName -Force
}

function Assert-ModImages($archive, $prefix) {
    foreach ($name in @('driftwood.png', 'driftwood_splinters.png')) {
        $path = "${prefix}mod_assets/images/$name"
        $entry = $archive.Entries | Where-Object { $_.FullName.Replace('\', '/') -ceq $path } | Select-Object -First 1
        if ($null -eq $entry -or $entry.Length -eq 0) {
            throw "Missing mod image in package: $path"
        }
    }
    $bushAssets = @(
        'bush_cover.png', 'bush_cover_night.png',
        'bush_base.png', 'b3_1.png', 'b3_2.png', 'b3_3.png', 'b3_4.png', 'b3_5.png', 'b3_6.png', 'b3_7.png',
        'b4_1.png', 'b4_2.png', 'b4_3.png', 'leaf.png',
        'nbush_base.png', 'nb3_1.png', 'nb3_2.png', 'nb3_3.png', 'nb3_4.png', 'nb3_5.png', 'nb3_6.png', 'nb3_7.png',
        'nb4_1.png', 'nb4_2.png', 'nb4_3.png', 'nleaf.png'
    )
    foreach ($name in $bushAssets) {
        $path = "assets/widescreen_bush/$name"
        $entry = $archive.Entries | Where-Object { $_.FullName.Replace('\', '/') -ceq $path } | Select-Object -First 1
        if ($null -eq $entry -or $entry.Length -eq 0) {
            throw "Missing widescreen bush image in package: $path"
        }
    }
    $uiAssets = @(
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
        'btn_refresh_normal.png',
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
    foreach ($name in $uiAssets) {
        $path = "assets/ui/$name"
        $entry = $archive.Entries | Where-Object { $_.FullName.Replace('\', '/') -ceq $path } | Select-Object -First 1
        if ($null -eq $entry -or $entry.Length -eq 0) {
            throw "Missing UI image in package: $path"
        }
    }
    $vfxAssets = @(
        'vfx_aurora_ribbon.png',
        'vfx_lilypad_ripple_arc.png',
        'vfx_rain_splash_ripple_sheet.png',
        'vfx_snowflakes_sheet_3x3.png'
    )
    foreach ($name in $vfxAssets) {
        $path = "assets/vfx/$name"
        $entry = $archive.Entries | Where-Object { $_.FullName.Replace('\', '/') -ceq $path } | Select-Object -First 1
        if ($null -eq $entry -or $entry.Length -eq 0) {
            throw "Missing VFX image in package: $path"
        }
    }
}

if (-not $WindowsOnly) {
    $apk = & (Join-Path $PSScriptRoot 'Get-ReleaseApk.ps1') -Android $android -ResourceDir $resourceDir
    [xml]$appStrings = Get-Content -LiteralPath (Join-Path $android 'app\src\main\res\values\strings.xml') -Raw -Encoding UTF8
    $appName = $appStrings.SelectSingleNode('/resources/string[@name="app_name"]').InnerText
    $androidName = "$appName.apk"
    if ($runnerBuild) { $androidName = 'pvz-relay-android-arm64-v8a-full.apk' }
    $androidPackage = [IO.Compression.ZipFile]::OpenRead($apk)
    try {
        Assert-ModImages $androidPackage 'assets/'
        if ($zombieFile) {
            $bundledZombie = $androidPackage.GetEntry('assets/ext_zombies.pak')
            if ($null -eq $bundledZombie -or $bundledZombie.Length -ne $zombieFile.Length) {
                throw "$androidName is missing or has an incomplete assets/ext_zombies.pak"
            }
            Write-Host "Verified $androidName assets/ext_zombies.pak ($($bundledZombie.Length) bytes)."
        }
        if ($mapFile) {
            $bundledMap = $androidPackage.GetEntry('assets/ext_maps.pak')
            if ($null -eq $bundledMap -or $bundledMap.Length -ne $mapFile.Length) {
                throw "$androidName is missing or has an incomplete assets/ext_maps.pak"
            }
            Write-Host "Verified $androidName assets/ext_maps.pak ($($bundledMap.Length) bytes)."
        }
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
}

$temporaryZip = Join-Path $release ('.release-' + [Guid]::NewGuid().ToString('N') + '.zip')
$baseZip = $null
try {
    if ($runnerBuild) {
        $baseZip = Join-Path $release ('.windows-base-' + [Guid]::NewGuid().ToString('N') + '.zip')
        $baseFiles = @($windowsFiles | Where-Object { [IO.Path]::GetFileName($_) -ne 'game_config.json' })
        Compress-Archive -LiteralPath ($baseFiles + @($windowsModAssets, $windowsBushAssets)) -DestinationPath $baseZip
        Push-Location -LiteralPath $root
        try {
            & $Python (Join-Path $PSScriptRoot 'Package-Release-Mirror.py') package-windows $baseZip $temporaryZip $resourceDir
            if ($LASTEXITCODE -ne 0) { throw "Windows packaging failed with exit code $LASTEXITCODE." }
        } finally { Pop-Location }
    } else {
        Compress-Archive -LiteralPath ($windowsFiles + $windowsResources + @($windowsModAssets, $windowsBushAssets)) -DestinationPath $temporaryZip
    }
    $windowsPackage = [IO.Compression.ZipFile]::OpenRead($temporaryZip)
    try {
        Assert-BundledResources $windowsPackage $windowsName -WindowsPackage
        Assert-ModImages $windowsPackage ''
    } finally {
        $windowsPackage.Dispose()
    }
    Move-Item -LiteralPath $temporaryZip -Destination (Join-Path $release $windowsName) -Force
    if (-not $WindowsOnly) {
        Copy-Item -LiteralPath $apk -Destination (Join-Path $release $androidName) -Force
    }
    Copy-Item -LiteralPath $chatWords -Destination $release -Force
    Copy-Item -LiteralPath $server -Destination (Join-Path $release $serverName) -Force
    if ($buildLinuxServer) {
        Copy-Item -LiteralPath $linuxServer -Destination (Join-Path $release $linuxServerName) -Force
    }
    Copy-Item -LiteralPath (Join-Path $windows 'game_config.json') -Destination $release -Force
} finally {
    if (Test-Path -LiteralPath $temporaryZip -PathType Leaf) {
        Remove-Item -LiteralPath $temporaryZip
    }
    if ($baseZip -and (Test-Path -LiteralPath $baseZip -PathType Leaf)) { Remove-Item -LiteralPath $baseZip }
}

$packageNames = @($windowsName, $serverName)
if ($buildLinuxServer) { $packageNames += $linuxServerName }
if (-not $WindowsOnly) { $packageNames += $androidName }
foreach ($name in $packageNames) {
    Write-Output (Join-Path $release $name)
}
