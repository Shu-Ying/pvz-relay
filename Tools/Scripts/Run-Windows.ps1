[CmdletBinding()]
param(
    [string]$SteamGameDir = 'G:\SteamLibrary\steamapps\common\Plants Vs Zombies',
    [string]$ResourceDir,
    [string]$ClientExe,
    [switch]$Upstream,
    [switch]$FullUnlockProfile,
    [switch]$PrepareOnly
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
$runtime = Join-Path $root 'local\windows'
$resources = if ($ResourceDir) { (Resolve-Path -LiteralPath $ResourceDir).Path } else { $SteamGameDir }
$pak = Join-Path $resources 'main.pak'
$properties = Join-Path $resources 'properties'

if (-not (Test-Path -LiteralPath $pak -PathType Leaf) -or
    -not (Test-Path -LiteralPath $properties -PathType Container)) {
    throw "Expected main.pak and properties in $resources"
}

$useResourceDir = [bool]$ResourceDir
$strings = Join-Path $properties 'LawnStrings.txt'
if (Test-Path -LiteralPath $strings -PathType Leaf) {
    $bytes = [IO.File]::ReadAllBytes($strings)
    $utf8 = [Text.UTF8Encoding]::new($false, $true)
    $hasUtf16Bom = $bytes.Length -ge 2 -and (
        ($bytes[0] -eq 0xFF -and $bytes[1] -eq 0xFE) -or
        ($bytes[0] -eq 0xFE -and $bytes[1] -eq 0xFF)
    )
    $needsChineseAssets = $false
    if (-not $hasUtf16Bom) {
        try {
            $null = $utf8.GetString($bytes)
        } catch [Text.DecoderFallbackException] {
            $gbk = [Text.Encoding]::GetEncoding(936)
            $needsChineseAssets = $gbk.GetString($bytes) -match '(?m)^\[PEASHOOTER\][ \t]*\r?\n[ \t]*[\p{IsCJKUnifiedIdeographs}]{2,}'
        }
    }

    if ($needsChineseAssets) {
        $prepared = Join-Path $root 'local\zh-CN'
        $preparedPak = Join-Path $prepared 'main.pak'
        $preparedStrings = Join-Path $prepared 'properties\LawnStrings.txt'
        $preparedData = Join-Path $prepared 'data'
        if ($Upstream) {
            throw 'This Steam Chinese patch requires the development client and prepared Chinese assets. See docs/i18n_plan.md.'
        }
        if (-not (Test-Path -LiteralPath $preparedPak -PathType Leaf) -or
            -not (Test-Path -LiteralPath $preparedStrings -PathType Leaf) -or
            -not (Test-Path -LiteralPath $preparedData -PathType Container) -or
            -not (Get-ChildItem -LiteralPath $preparedData -Filter '*.txt.local' -File | Select-Object -First 1) -or
            (Get-FileHash -LiteralPath $pak).Hash -ne (Get-FileHash -LiteralPath $preparedPak).Hash) {
            throw 'This Steam Chinese patch contains GBK text. Prepare matching UTF-8 text and font assets with Tools/Scripts/Prepare-Steam-Chinese.py. See docs/i18n_plan.md.'
        }
        try {
            $null = $utf8.GetString([IO.File]::ReadAllBytes($preparedStrings))
        } catch [Text.DecoderFallbackException] {
            throw 'The prepared Chinese strings are not valid UTF-8. Regenerate local/zh-CN using Tools/Scripts/Prepare-Steam-Chinese.py.'
        }
        $resources = $prepared
        $useResourceDir = $true
    }
}

if ($useResourceDir -and -not $Upstream) {
    & (Join-Path $PSScriptRoot 'Update-ChineseAssets.ps1') -ResourceDir $resources
}

New-Item -ItemType Directory -Path $runtime -Force | Out-Null
if (-not $useResourceDir) {
    Copy-Item -LiteralPath $pak -Destination (Join-Path $runtime 'main.pak') -Force
    New-Item -ItemType Directory -Path (Join-Path $runtime 'properties') -Force | Out-Null
    Get-ChildItem -LiteralPath $properties -Force | ForEach-Object {
        Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $runtime 'properties') -Recurse -Force
    }
}

if ($Upstream) {
    if ($ClientExe) { throw 'Use either -Upstream or -ClientExe.' }
    $executable = Join-Path $runtime 'pvz-portable-windows-msvc-x64-static.exe'
} else {
    $executable = Join-Path $runtime 'pvz-portable-dev.exe'
    if ($ClientExe -or -not $PrepareOnly) {
        if (-not $ClientExe) { $ClientExe = Join-Path $root 'build\windows\Release\pvz-portable.exe' }
        $clientPath = (Resolve-Path -LiteralPath $ClientExe).Path
        if ($clientPath -ne $executable) {
            Copy-Item -LiteralPath $clientPath -Destination $executable -Force
        }
        $relayExe = Join-Path (Split-Path -Parent $clientPath) 'pvz-relay-prototype.exe'
        $runtimeRelay = Join-Path $runtime 'pvz-relay-prototype.exe'
        if ((Test-Path -LiteralPath $relayExe -PathType Leaf) -and $relayExe -ne $runtimeRelay) {
            Copy-Item -LiteralPath $relayExe -Destination $runtimeRelay -Force
        }
    }
    $bushSourceDir = Join-Path $root 'assets\widescreen_bush'
    if (-not (Test-Path -LiteralPath $bushSourceDir -PathType Container)) {
        $bushSourceDir = Join-Path $root 'client\assets\widescreen_bush'
    }
    $runtimeBushDir = Join-Path $runtime 'assets\widescreen_bush'
    New-Item -ItemType Directory -Path $runtimeBushDir -Force | Out-Null
    $requiredBushAssets = @(
        'bush_cover.png', 'bush_cover_night.png',
        'bush_base.png', 'b3_1.png', 'b3_2.png', 'b3_3.png', 'b3_4.png', 'b3_5.png', 'b3_6.png', 'b3_7.png',
        'b4_1.png', 'b4_2.png', 'b4_3.png', 'leaf.png',
        'nbush_base.png', 'nb3_1.png', 'nb3_2.png', 'nb3_3.png', 'nb3_4.png', 'nb3_5.png', 'nb3_6.png', 'nb3_7.png',
        'nb4_1.png', 'nb4_2.png', 'nb4_3.png', 'nleaf.png'
    )
    foreach ($name in $requiredBushAssets) {
        $src = Join-Path $bushSourceDir $name
        if (-not (Test-Path -LiteralPath $src -PathType Leaf)) {
            throw "Missing widescreen bush asset: $src"
        }
        Copy-Item -LiteralPath $src -Destination (Join-Path $runtimeBushDir $name) -Force
    }
    $uiSourceDir = Join-Path $root 'assets\ui'
    if (-not (Test-Path -LiteralPath $uiSourceDir -PathType Container)) {
        $uiSourceDir = Join-Path $root 'client\assets\ui'
    }
    $runtimeUiDir = Join-Path $runtime 'assets\ui'
    New-Item -ItemType Directory -Path $runtimeUiDir -Force | Out-Null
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
        'plant_info_badge.png'
    )
    $uiFont = Join-Path $root 'local\zh-CN\data\zh-CN-font.ttf'
    if (Test-Path -LiteralPath $uiFont -PathType Leaf) {
        Copy-Item -LiteralPath $uiFont -Destination $runtimeUiDir -Force
    }
    foreach ($name in $requiredUiAssets) {
        $src = Join-Path $uiSourceDir $name
        if (-not (Test-Path -LiteralPath $src -PathType Leaf)) {
            throw "Missing UI asset: $src"
        }
        Copy-Item -LiteralPath $src -Destination (Join-Path $runtimeUiDir $name) -Force
    }
    $vfxSourceDir = Join-Path $root 'assets\vfx'
    if (-not (Test-Path -LiteralPath $vfxSourceDir -PathType Container)) {
        $vfxSourceDir = Join-Path $root 'client\assets\vfx'
    }
    $runtimeVfxDir = Join-Path $runtime 'assets\vfx'
    New-Item -ItemType Directory -Path $runtimeVfxDir -Force | Out-Null
    foreach ($name in @('vfx_aurora_ribbon.png', 'vfx_lilypad_ripple_arc.png', 'vfx_rain_splash_ripple_sheet.png', 'vfx_snowflakes_sheet_3x3.png')) {
        $src = Join-Path $vfxSourceDir $name
        if (-not (Test-Path -LiteralPath $src -PathType Leaf)) {
            throw "Missing VFX asset: $src"
        }
        Copy-Item -LiteralPath $src -Destination (Join-Path $runtimeVfxDir $name) -Force
    }
    $modSourceDir = Join-Path $root 'assets\mod_assets\images'
    if (-not (Test-Path -LiteralPath $modSourceDir -PathType Container)) {
        $modSourceDir = Join-Path $root 'client\assets\mod_assets\images'
    }
    $runtimeModDir = Join-Path $runtime 'mod_assets\images'
    New-Item -ItemType Directory -Path $runtimeModDir -Force | Out-Null
    foreach ($name in @('driftwood.png', 'driftwood_splinters.png')) {
        $src = Join-Path $modSourceDir $name
        if (-not (Test-Path -LiteralPath $src -PathType Leaf)) {
            throw "Missing mod asset: $src"
        }
        Copy-Item -LiteralPath $src -Destination (Join-Path $runtimeModDir $name) -Force
    }
}

if ($PrepareOnly) {
    if ($useResourceDir) {
        Write-Output "Game resources ready in $resources"
    }
    Write-Output "Runtime files ready in $runtime"
    return
}

if (-not (Test-Path -LiteralPath $executable -PathType Leaf)) {
    throw "Client executable missing: $executable"
}

$launchArguments = @()
if (-not $Upstream) { $launchArguments += '-windowed' }
if ($useResourceDir) { $launchArguments += "-resdir=`"$resources`"" }
if ($FullUnlockProfile) {
    $saveDir = Join-Path $root 'local\play-chinese'
    $userData = Join-Path $saveDir 'userdata'
    $profileIndex = Join-Path $userData 'users.dat'
    if (-not (Test-Path -LiteralPath $profileIndex -PathType Leaf)) {
        $seed = Join-Path $PSScriptRoot 'profiles\pvz-full-unlock'
        New-Item -ItemType Directory -Path $userData -Force | Out-Null
        # Install the profile index last, so a failed first launch can be retried.
        foreach ($name in 'user1.dat', 'users.dat') {
            $destination = Join-Path $userData $name
            if (-not (Test-Path -LiteralPath $destination -PathType Leaf)) {
                [IO.File]::Copy((Join-Path $seed $name), $destination)
            }
        }
    }
    $launchArguments += "-savedir=`"$saveDir`""
}
if ($launchArguments.Count -eq 0) {
    Start-Process -FilePath $executable -WorkingDirectory $runtime
} else {
    Start-Process -FilePath $executable -WorkingDirectory $runtime -ArgumentList $launchArguments
}
