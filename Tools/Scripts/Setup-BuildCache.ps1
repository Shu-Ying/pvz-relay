[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$CacheRoot,
    [string]$MainRepoRoot,
    [int]$GradleHeapGb = 6,
    [string]$SccacheSize = '20G',
    [switch]$InstallSccache,
    [switch]$RefreshSharedInstalled,
    [switch]$CleanLegacyCxx,
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'Vcpkg-CacheHelper.ps1')

if ($GradleHeapGb -lt 2 -or $GradleHeapGb -gt 64) {
    throw "GradleHeapGb must be between 2 and 64 (got $GradleHeapGb)."
}

$CacheRoot = [IO.Path]::GetFullPath($CacheRoot)
if (-not $MainRepoRoot) {
    $MainRepoRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
} else {
    $MainRepoRoot = [IO.Path]::GetFullPath($MainRepoRoot)
}

$clientDir = Join-Path $MainRepoRoot 'client'
$vcpkgConfigPath = Join-Path $clientDir 'vcpkg-configuration.json'
if (-not (Test-Path -LiteralPath $vcpkgConfigPath -PathType Leaf)) {
    throw "Missing client/vcpkg-configuration.json under $MainRepoRoot"
}
$expectedBaseline = (Get-Content -LiteralPath $vcpkgConfigPath -Raw -Encoding UTF8 |
    ConvertFrom-Json).'default-registry'.baseline
if (-not $expectedBaseline) {
    throw "Could not read default-registry.baseline from $vcpkgConfigPath"
}

$vcpkgDest = Join-Path $CacheRoot 'vcpkg'
$archivesDest = Join-Path $CacheRoot 'vcpkg-archives'
$downloadsDest = Join-Path $CacheRoot 'vcpkg-downloads'
$sharedInstalledDest = Join-Path $CacheRoot 'vcpkg-installed'
$sccacheDir = Join-Path $CacheRoot 'sccache'

function Write-StepLog([string]$Message) {
    if ($DryRun) {
        Write-Host "[DRY-RUN] $Message"
    } else {
        Write-Host "[setup-cache] $Message"
    }
}

function Invoke-RobocopySync {
    param(
        [Parameter(Mandatory)][string]$Source,
        [Parameter(Mandatory)][string]$Destination,
        [string[]]$ExtraArgs = @()
    )
    if (-not (Test-Path -LiteralPath $Source -PathType Container)) { return }
    if ($DryRun) {
        Write-StepLog "Sync '$Source' -> '$Destination' (args: $($ExtraArgs -join ' '))"
        return
    }
    New-Item -ItemType Directory -Path $Destination -Force | Out-Null
    $ErrorActionPreference = 'Continue'
    & robocopy.exe $Source $Destination /E /R:2 /W:1 /NFL /NDL /NJH /NJS /NP @ExtraArgs | Out-Null
    $rc = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    if ($rc -ge 8) {
        throw "robocopy failed ($rc): '$Source' -> '$Destination'"
    }
}

function Test-ValidVcpkgInstalledSource {
    param(
        [Parameter(Mandatory)][string]$InstalledRoot,
        [Parameter(Mandatory)][string]$Triplet
    )
    $sdlCfg = Join-Path $InstalledRoot "$Triplet\share\sdl3\SDL3Config.cmake"
    $statusFile = Join-Path $InstalledRoot 'vcpkg\status'
    if (-not (Test-Path -LiteralPath $sdlCfg -PathType Leaf) -or
        -not (Test-Path -LiteralPath $statusFile -PathType Leaf)) {
        return $false
    }
    $statusText = [IO.File]::ReadAllText($statusFile, [Text.UTF8Encoding]::new($false))
    foreach ($pkg in @('freetype', 'libjpeg-turbo', 'libopenmpt', 'libpng', 'sdl3', 'sdl3-mixer', 'zlib')) {
        if ($statusText -notmatch "(?m)^Package:\s*$([regex]::Escape($pkg))\s*$") {
            return $false
        }
    }
    return $true
}

Write-Host "=== pvz-relay Build Cache Setup ==="
Write-Host "  MainRepoRoot : $MainRepoRoot"
Write-Host "  CacheRoot    : $CacheRoot"
Write-Host "  Baseline     : $expectedBaseline"
Write-Host "  DryRun       : $DryRun"

# 1. Slim vcpkg migration (exclude buildtrees/ and downloads/)
$localVcpkgSrc = Join-Path $MainRepoRoot 'local\vcpkg'
$vcpkgReady = (Test-Path -LiteralPath (Join-Path $vcpkgDest '.git')) -and
    (Test-Path -LiteralPath (Join-Path $vcpkgDest 'vcpkg.exe') -PathType Leaf)
if (-not $vcpkgReady) {
    if (Test-Path -LiteralPath $localVcpkgSrc -PathType Container) {
        Write-StepLog "Migrate slim vcpkg from '$localVcpkgSrc' -> '$vcpkgDest' (skipping buildtrees/, downloads/)"
        Invoke-RobocopySync -Source $localVcpkgSrc -Destination $vcpkgDest -ExtraArgs @('/XD', 'buildtrees', 'downloads')
    } else {
        Write-Warning "Neither '$vcpkgDest' nor '$localVcpkgSrc' exists. Clone vcpkg into '$vcpkgDest' and run bootstrap-vcpkg.bat -disableMetrics."
    }
} else {
    Write-StepLog "Shared vcpkg checkout already present: $vcpkgDest"
}

$disableMetricsFile = Join-Path $vcpkgDest 'vcpkg.disable-metrics'
if (-not (Test-Path -LiteralPath $disableMetricsFile -PathType Leaf)) {
    Write-StepLog "Ensure disable-metrics marker: $disableMetricsFile"
    if (-not $DryRun -and (Test-Path -LiteralPath $vcpkgDest -PathType Container)) {
        New-Item -ItemType File -Path $disableMetricsFile -Force | Out-Null
    }
}

$vcpkgCheckDir = if (Test-Path -LiteralPath (Join-Path $vcpkgDest '.git')) {
    $vcpkgDest
} elseif ($DryRun -and (Test-Path -LiteralPath (Join-Path $localVcpkgSrc '.git'))) {
    $localVcpkgSrc
} else {
    $null
}
if ($vcpkgCheckDir) {
    $ErrorActionPreference = 'Continue'
    $objType = (& git.exe -C $vcpkgCheckDir cat-file -t $expectedBaseline 2>&1)
    $gitExit = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    if ($gitExit -ne 0) {
        throw "vcpkg checkout '$vcpkgCheckDir' is missing baseline $expectedBaseline ($objType)."
    }
    Write-StepLog "Verified vcpkg baseline $expectedBaseline in '$vcpkgCheckDir' (git object type: $objType)"
}

# 2. Merge local vcpkg archives & downloads (zero re-download, skip existing files)
$localAppArchives = Join-Path $env:LOCALAPPDATA 'vcpkg\archives'
if (Test-Path -LiteralPath $localAppArchives -PathType Container) {
    Write-StepLog "Merge archives '$localAppArchives' -> '$archivesDest' (copy missing only)"
    Invoke-RobocopySync -Source $localAppArchives -Destination $archivesDest -ExtraArgs @('/XC', '/XN', '/XO')
} else {
    Write-StepLog "Ensure archives directory: $archivesDest"
    if (-not $DryRun) { New-Item -ItemType Directory -Path $archivesDest -Force | Out-Null }
}

foreach ($dlSrc in @(
    (Join-Path $env:LOCALAPPDATA 'vcpkg\downloads'),
    (Join-Path $localVcpkgSrc 'downloads')
)) {
    if (Test-Path -LiteralPath $dlSrc -PathType Container) {
        Write-StepLog "Merge downloads '$dlSrc' -> '$downloadsDest' (copy missing only)"
        Invoke-RobocopySync -Source $dlSrc -Destination $downloadsDest -ExtraArgs @('/XC', '/XN', '/XO')
    }
}
if (-not $DryRun) {
    New-Item -ItemType Directory -Path $downloadsDest, $sharedInstalledDest, $sccacheDir -Force | Out-Null
}

# 3. Prepare shared read-only vcpkg-installed + fingerprint stamps
$ndkPath = Get-PvzAndroidNdkPath
if ($ndkPath) {
    $androidToolchainId = Get-PvzAndroidNdkToolchainId -NdkPath $ndkPath
    $androidFp = Get-PvzVcpkgFingerprint -ClientDir $clientDir -Triplet 'arm64-android' -ToolchainId $androidToolchainId
    $androidStamp = Join-Path $sharedInstalledDest '.pvz-vcpkg-manifest.arm64-android.sha256'
    $androidTripletDest = Join-Path $sharedInstalledDest 'arm64-android'
    $androidUpToDate = (-not $RefreshSharedInstalled) -and
        (Test-Path -LiteralPath $androidTripletDest -PathType Container) -and
        (Test-Path -LiteralPath $androidStamp -PathType Leaf) -and
        ((Get-Content -LiteralPath $androidStamp -Raw -Encoding UTF8).Trim() -ceq $androidFp)
    if ($androidUpToDate) {
        Write-StepLog "Shared arm64-android vcpkg_installed is already up to date (sha256=$($androidFp.Substring(0, 12)))"
    } else {
        $cxxReleaseDir = Join-Path $MainRepoRoot 'client\android\app\.cxx\Release'
        $androidSrc = $null
        if (Test-Path -LiteralPath $cxxReleaseDir -PathType Container) {
            $candidates = Get-ChildItem -LiteralPath $cxxReleaseDir -Directory -ErrorAction SilentlyContinue |
                Sort-Object LastWriteTimeUtc -Descending
            foreach ($cand in $candidates) {
                $installedCand = Join-Path $cand.FullName 'arm64-v8a\vcpkg_installed'
                if (Test-ValidVcpkgInstalledSource -InstalledRoot $installedCand -Triplet 'arm64-android') {
                    $androidSrc = $installedCand
                    break
                }
            }
        }
        if ($androidSrc) {
            Write-StepLog "Sync arm64-android from '$androidSrc' -> '$sharedInstalledDest' (excluding vcpkg/blds)"
            Invoke-RobocopySync -Source (Join-Path $androidSrc 'arm64-android') -Destination $androidTripletDest -ExtraArgs @('/MIR')
            Write-StepLog "Write stamp '$androidStamp' = $androidFp ($androidToolchainId)"
            if (-not $DryRun) {
                [IO.File]::WriteAllText($androidStamp, "$androidFp`n", [Text.UTF8Encoding]::new($false))
            }
        } else {
            Write-StepLog "No prebuilt arm64-android vcpkg_installed found in '$cxxReleaseDir'; first Android build will populate local .cxx, then re-run with -RefreshSharedInstalled."
        }
    }
} else {
    Write-StepLog "Android NDK not detected; skipping arm64-android shared vcpkg_installed seeding."
}

$vsPath = Get-PvzVisualStudioInstallPath
if ($vsPath) {
    $winToolchainId = Get-PvzMsvcToolchainId -VsInstallPath $vsPath
    $winFp = Get-PvzVcpkgFingerprint -ClientDir $clientDir -Triplet 'x64-windows-static' -ToolchainId $winToolchainId
    $winStamp = Join-Path $sharedInstalledDest '.pvz-vcpkg-manifest.x64-windows-static.sha256'
    $winTripletDest = Join-Path $sharedInstalledDest 'x64-windows-static'
    $winUpToDate = (-not $RefreshSharedInstalled) -and
        (Test-Path -LiteralPath $winTripletDest -PathType Container) -and
        (Test-Path -LiteralPath $winStamp -PathType Leaf) -and
        ((Get-Content -LiteralPath $winStamp -Raw -Encoding UTF8).Trim() -ceq $winFp)
    if ($winUpToDate) {
        Write-StepLog "Shared x64-windows-static vcpkg_installed is already up to date (sha256=$($winFp.Substring(0, 12)))"
    } else {
        $winSrc = Join-Path $MainRepoRoot 'build\windows\vcpkg_installed'
        if (Test-ValidVcpkgInstalledSource -InstalledRoot $winSrc -Triplet 'x64-windows-static') {
            Write-StepLog "Sync x64-windows-static from '$winSrc' -> '$sharedInstalledDest' (excluding vcpkg/blds)"
            Invoke-RobocopySync -Source (Join-Path $winSrc 'x64-windows-static') -Destination $winTripletDest -ExtraArgs @('/MIR')
            Write-StepLog "Write stamp '$winStamp' = $winFp ($winToolchainId)"
            if (-not $DryRun) {
                [IO.File]::WriteAllText($winStamp, "$winFp`n", [Text.UTF8Encoding]::new($false))
            }
        } else {
            Write-StepLog "No valid x64-windows-static vcpkg_installed found in '$winSrc'; first Windows build will populate local build/windows, then re-run with -RefreshSharedInstalled."
        }
    }
} else {
    Write-StepLog "Visual Studio C++ toolchain not detected; skipping x64-windows-static shared vcpkg_installed seeding."
}

# 4. Write User-level environment variables (intentionally NOT setting global RUSTC_WRAPPER)
$envMap = [ordered]@{
    VCPKG_ROOT                     = $vcpkgDest
    ANDROID_VCPKG_ROOT             = $vcpkgDest
    VCPKG_DEFAULT_BINARY_CACHE     = $archivesDest
    VCPKG_BINARY_SOURCES           = "clear;files,$archivesDest,readwrite"
    VCPKG_DOWNLOADS                = $downloadsDest
    VCPKG_DISABLE_METRICS          = '1'
    PVZ_SHARED_VCPKG_INSTALLED_DIR = $sharedInstalledDest
    SCCACHE_DIR                    = $sccacheDir
    SCCACHE_CACHE_SIZE             = $SccacheSize
}
foreach ($entry in $envMap.GetEnumerator()) {
    Write-StepLog "Set User env $($entry.Key) = $($entry.Value)"
    if (-not $DryRun) {
        [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, 'User')
    }
}

# 5. Generate/merge ~/.gradle/gradle.properties (preserve user proxy / custom settings)
$gradleDir = Join-Path $env:USERPROFILE '.gradle'
$gradlePropsPath = Join-Path $gradleDir 'gradle.properties'
$managedProps = [ordered]@{
    'org.gradle.jvmargs'             = "-Xmx${GradleHeapGb}g -XX:MaxMetaspaceSize=1g"
    'org.gradle.caching'             = 'true'
    'org.gradle.parallel'            = 'true'
    'org.gradle.configuration-cache' = 'true'
}
$existingLines = if (Test-Path -LiteralPath $gradlePropsPath -PathType Leaf) {
    Get-Content -LiteralPath $gradlePropsPath -Encoding UTF8
} else {
    @()
}
$seenKeys = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
$mergedLines = [Collections.Generic.List[string]]::new()
foreach ($line in $existingLines) {
    if ($line -match '^\s*([A-Za-z0-9_.-]+)\s*=') {
        $key = $Matches[1]
        if ($managedProps.Contains($key)) {
            if ($seenKeys.Add($key)) {
                $mergedLines.Add("$key=$($managedProps[$key])")
            }
            continue
        }
    }
    $mergedLines.Add($line)
}
foreach ($entry in $managedProps.GetEnumerator()) {
    if ($seenKeys.Add($entry.Key)) {
        $mergedLines.Add("$($entry.Key)=$($entry.Value)")
    }
}
Write-StepLog "Merge Gradle user properties -> '$gradlePropsPath':"
foreach ($line in $mergedLines) {
    $display = if ($line -match '(?i)(password|token|secret|key\s*=|auth)') {
        ($line -replace '(=).*', '$1***REDACTED***')
    } else {
        $line
    }
    Write-Host "    $display"
}
if (-not $DryRun) {
    New-Item -ItemType Directory -Path $gradleDir -Force | Out-Null
    [IO.File]::WriteAllText($gradlePropsPath, (($mergedLines -join "`n") + "`n"), [Text.UTF8Encoding]::new($false))
}

# 6. Optional -InstallSccache
if ($InstallSccache) {
    $existingSccache = Find-PvzSccache
    if ($existingSccache) {
        Write-StepLog "sccache already installed at: $existingSccache"
    } else {
        Write-StepLog "Install sccache via: winget install --id Mozilla.sccache -e"
        if (-not $DryRun) {
            & winget install --id Mozilla.sccache -e
            if ($LASTEXITCODE -ne 0) {
                throw "winget install Mozilla.sccache failed with exit code $LASTEXITCODE"
            }
        }
    }
}

# 7. Optional -CleanLegacyCxx
if ($CleanLegacyCxx) {
    $cxxReleaseDir = Join-Path $MainRepoRoot 'client\android\app\.cxx\Release'
    if (Test-Path -LiteralPath $cxxReleaseDir -PathType Container) {
        $dirs = @(Get-ChildItem -LiteralPath $cxxReleaseDir -Directory | Sort-Object LastWriteTimeUtc -Descending)
        if ($dirs.Count -gt 1) {
            $keep = $dirs[0]
            $remove = $dirs[1..($dirs.Count - 1)]
            $bytes = ($remove | ForEach-Object {
                (Get-ChildItem -LiteralPath $_.FullName -Recurse -File -Force -ErrorAction SilentlyContinue |
                    Measure-Object -Property Length -Sum).Sum
            } | Measure-Object -Sum).Sum
            $mb = [math]::Round(($bytes / 1MB), 2)
            Write-StepLog "CleanLegacyCxx: keep newest '$($keep.Name)', remove $($remove.Count) legacy dir(s) (~$mb MB): $(($remove | Select-Object -ExpandProperty Name) -join ', ')"
            if (-not $DryRun) {
                foreach ($d in $remove) {
                    Remove-Item -LiteralPath $d.FullName -Recurse -Force
                }
            }
        } else {
            Write-StepLog "CleanLegacyCxx: <= 1 directory in '$cxxReleaseDir'; nothing to remove."
        }
    }
}

Write-Host "Done."
