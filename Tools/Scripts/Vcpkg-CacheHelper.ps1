# Shared build cache, vcpkg resolution, and sccache helpers for pvz-relay.
# Dot-sourced by Setup-BuildCache.ps1, Build-Windows.ps1, Build-Android.ps1, and Build-Release.ps1.

function Get-PvzSha256HexFromUtf8String {
    param([Parameter(Mandatory)][string]$Text)
    $bytes = [Text.UTF8Encoding]::new($false).GetBytes($Text)
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        $hash = $sha.ComputeHash($bytes)
        return ([BitConverter]::ToString($hash).Replace('-', '').ToLowerInvariant())
    } finally {
        $sha.Dispose()
    }
}

function Get-PvzNormalizedFileSha256 {
    param([Parameter(Mandatory)][string]$Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "Expected file for vcpkg fingerprint is missing: $Path"
    }
    $text = [IO.File]::ReadAllText($Path, [Text.UTF8Encoding]::new($false))
    $normalized = $text.Replace("`r`n", "`n")
    return Get-PvzSha256HexFromUtf8String -Text $normalized
}

function Get-PvzVisualStudioInstallPath {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path -LiteralPath $vswhere -PathType Leaf)) {
        return $null
    }
    foreach ($range in @('[18.0,19.0)', '[17.0,18.0)')) {
        $vs = & $vswhere -latest -version $range -products '*' `
            -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 Microsoft.VisualStudio.Component.VC.CMake.Project `
            -property installationPath
        if ($vs) { return $vs.Trim() }
    }
    return $null
}

function Get-PvzMsvcToolchainId {
    param([string]$VsInstallPath)
    if ($VsInstallPath) {
        $verFile = Join-Path $VsInstallPath 'VC\Auxiliary\Build\Microsoft.VCToolsVersion.default.txt'
        if (Test-Path -LiteralPath $verFile -PathType Leaf) {
            $ver = (Get-Content -LiteralPath $verFile -Raw -Encoding UTF8).Trim()
            if ($ver) { return "msvc-$ver" }
        }
    }
    return 'msvc-unknown'
}

function Get-PvzAndroidNdkPath {
    foreach ($candidate in @($env:ANDROID_NDK, $env:ANDROID_NDK_HOME, $env:ANDROID_NDK_ROOT)) {
        if ($candidate -and (Test-Path -LiteralPath $candidate -PathType Container)) {
            return (Resolve-Path -LiteralPath $candidate).Path
        }
    }
    if ($env:ANDROID_HOME) {
        $ndkRoot = Join-Path $env:ANDROID_HOME 'ndk'
        if (Test-Path -LiteralPath $ndkRoot -PathType Container) {
            $latest = Get-ChildItem -LiteralPath $ndkRoot -Directory -ErrorAction SilentlyContinue |
                Sort-Object Name -Descending | Select-Object -First 1
            if ($latest) { return $latest.FullName }
        }
    }
    return $null
}

function Get-PvzAndroidNdkToolchainId {
    param([string]$NdkPath)
    if ($NdkPath -and (Test-Path -LiteralPath $NdkPath -PathType Container)) {
        $props = Join-Path $NdkPath 'source.properties'
        if (Test-Path -LiteralPath $props -PathType Leaf) {
            $raw = [IO.File]::ReadAllText($props, [Text.UTF8Encoding]::new($false))
            if ($raw -match '(?m)^Pkg\.Revision\s*=\s*(.+)$') {
                $rev = $Matches[1].Trim()
                if ($rev) { return "ndk-$rev" }
            }
        }
        $leaf = Split-Path -Leaf $NdkPath
        if ($leaf) { return "ndk-$leaf" }
    }
    return 'ndk-unknown'
}

function Get-PvzVcpkgFingerprint {
    param(
        [Parameter(Mandatory)][string]$ClientDir,
        [Parameter(Mandatory)][string]$Triplet,
        [Parameter(Mandatory)][string]$ToolchainId
    )
    $manifestHash = Get-PvzNormalizedFileSha256 -Path (Join-Path $ClientDir 'vcpkg.json')
    $configHash = Get-PvzNormalizedFileSha256 -Path (Join-Path $ClientDir 'vcpkg-configuration.json')
    $overlayPath = Join-Path $ClientDir "CMake\triplets\$Triplet.cmake"
    $overlayHash = if (Test-Path -LiteralPath $overlayPath -PathType Leaf) {
        Get-PvzNormalizedFileSha256 -Path $overlayPath
    } else {
        'none'
    }
    $payload = "version=1`ntriplet=$Triplet`ntoolchain=$ToolchainId`nvcpkg.json=$manifestHash`nvcpkg-configuration.json=$configHash`noverlay-triplet=$overlayHash`n"
    return Get-PvzSha256HexFromUtf8String -Text $payload
}

function Resolve-PvzVcpkgRoot {
    param(
        [Parameter(Mandatory)][string]$RepoRoot,
        [string]$VsInstallPath,
        [switch]$RequireGit
    )
    $localVcpkg = Join-Path $RepoRoot 'local\vcpkg'
    $gitCandidates = if ($RequireGit) {
        @($env:ANDROID_VCPKG_ROOT, $localVcpkg, $env:VCPKG_ROOT)
    } else {
        @($env:VCPKG_ROOT, $env:ANDROID_VCPKG_ROOT, $localVcpkg)
    }
    foreach ($candidate in ($gitCandidates | Where-Object { $_ -and $_.Trim() } | Select-Object -Unique)) {
        $trimmed = $candidate.Trim()
        if ((Test-Path -LiteralPath (Join-Path $trimmed 'scripts\buildsystems\vcpkg.cmake') -PathType Leaf) -and
            (Test-Path -LiteralPath (Join-Path $trimmed '.git'))) {
            $resolved = (Resolve-Path -LiteralPath $trimmed).Path
            return [pscustomobject]@{
                Path      = $resolved
                Toolchain = (Join-Path $resolved 'scripts\buildsystems\vcpkg.cmake')
                HasGit    = $true
            }
        }
    }
    if ($RequireGit) {
        return $null
    }
    $fallbackCandidates = @($env:VCPKG_ROOT)
    if ($VsInstallPath) {
        $fallbackCandidates += (Join-Path $VsInstallPath 'VC\vcpkg')
    }
    foreach ($candidate in ($fallbackCandidates | Where-Object { $_ -and $_.Trim() } | Select-Object -Unique)) {
        $trimmed = $candidate.Trim()
        if (Test-Path -LiteralPath (Join-Path $trimmed 'scripts\buildsystems\vcpkg.cmake') -PathType Leaf) {
            $resolved = (Resolve-Path -LiteralPath $trimmed).Path
            return [pscustomobject]@{
                Path      = $resolved
                Toolchain = (Join-Path $resolved 'scripts\buildsystems\vcpkg.cmake')
                HasGit    = (Test-Path -LiteralPath (Join-Path $resolved '.git'))
            }
        }
    }
    return $null
}

function Resolve-PvzSharedVcpkgInstalled {
    param(
        [Parameter(Mandatory)][string]$ClientDir,
        [Parameter(Mandatory)][string]$Triplet,
        [Parameter(Mandatory)][string]$ToolchainId,
        [switch]$ForceVcpkgInstall
    )
    $expected = Get-PvzVcpkgFingerprint -ClientDir $ClientDir -Triplet $Triplet -ToolchainId $ToolchainId
    $shared = if ($env:PVZ_SHARED_VCPKG_INSTALLED_DIR) { $env:PVZ_SHARED_VCPKG_INSTALLED_DIR.Trim() } else { '' }
    if ($ForceVcpkgInstall) {
        return [pscustomobject]@{
            Hit         = $false
            SharedDir   = $shared
            Fingerprint = $expected
            Reason      = 'ForceVcpkgInstall was requested'
        }
    }
    if (-not $shared) {
        return [pscustomobject]@{
            Hit         = $false
            SharedDir   = ''
            Fingerprint = $expected
            Reason      = 'PVZ_SHARED_VCPKG_INSTALLED_DIR is not set'
        }
    }
    $tripletDir = Join-Path $shared $Triplet
    $stampFile = Join-Path $shared ".pvz-vcpkg-manifest.$Triplet.sha256"
    if (-not (Test-Path -LiteralPath $tripletDir -PathType Container)) {
        return [pscustomobject]@{
            Hit         = $false
            SharedDir   = $shared
            Fingerprint = $expected
            Reason      = "missing triplet directory $tripletDir"
        }
    }
    if (-not (Test-Path -LiteralPath $stampFile -PathType Leaf)) {
        return [pscustomobject]@{
            Hit         = $false
            SharedDir   = $shared
            Fingerprint = $expected
            Reason      = "missing fingerprint stamp $stampFile"
        }
    }
    $actual = (Get-Content -LiteralPath $stampFile -Raw -Encoding UTF8).Trim()
    if (-not [string]::Equals($actual, $expected, [StringComparison]::OrdinalIgnoreCase)) {
        return [pscustomobject]@{
            Hit         = $false
            SharedDir   = $shared
            Fingerprint = $expected
            Reason      = "fingerprint mismatch (found $($actual.Substring(0, [Math]::Min(12, $actual.Length))), expected $($expected.Substring(0, 12)))"
        }
    }
    $resolvedShared = (Resolve-Path -LiteralPath $shared).Path
    return [pscustomobject]@{
        Hit         = $true
        SharedDir   = $resolvedShared
        Fingerprint = $expected
        Reason      = 'ok'
    }
}

function Find-PvzSccache {
    param([switch]$NoSccache)
    if ($NoSccache -or $env:PVZ_NO_SCCACHE -eq '1') {
        return $null
    }
    $cmd = Get-Command sccache.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($cmd) { return $cmd.Source }
    foreach ($candidate in @(
        (Join-Path $env:USERPROFILE '.cargo\bin\sccache.exe'),
        (Join-Path $env:LOCALAPPDATA 'Microsoft\WinGet\Links\sccache.exe')
    )) {
        if ($candidate -and (Test-Path -LiteralPath $candidate -PathType Leaf)) {
            return (Resolve-Path -LiteralPath $candidate).Path
        }
    }
    return $null
}

function Add-PvzRustFlags {
    param(
        [string]$Existing,
        [string[]]$Additions
    )
    $result = if ($Existing) { $Existing.Trim() } else { '' }
    foreach ($flag in $Additions) {
        if (-not $flag -or -not $flag.Trim()) { continue }
        $trimmed = $flag.Trim()
        if ($result -notlike "*$trimmed*") {
            $result = if ($result) { "$result $trimmed" } else { $trimmed }
        }
    }
    return $result
}
