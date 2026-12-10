#Requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$SourceSha,
    [string]$ReleaseTag,
    [bool]$DryRun = $true,
    [bool]$SyncGameConfig = $true,
    [string]$CacheRoot = 'C:\build-cache\pvz-relay',
    [string]$ReleasesDir = 'C:\Users\Administrator\Desktop\PVZ\releases',
    [string]$ServerDir = 'C:\Users\Administrator\Desktop\PVZ',
    [string]$ServiceName = 'PvZRelayServer',
    [string]$ResourceZip = 'C:\Users\Administrator\release-inputs\zh-CN-steam-1096-v1.zip',
    [switch]$IncludeHdTextures
)

$ErrorActionPreference = 'Stop'
[Diagnostics.Process]::GetCurrentProcess().PriorityClass = 'BelowNormal'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path
$cache = [IO.Path]::GetFullPath($CacheRoot).TrimEnd('\', '/')
if ($cache.Equals($root, [StringComparison]::OrdinalIgnoreCase) -or
    $cache.StartsWith("$root\", [StringComparison]::OrdinalIgnoreCase) -or
    ($env:GITHUB_WORKSPACE -and ($cache.Equals($env:GITHUB_WORKSPACE, [StringComparison]::OrdinalIgnoreCase) -or
        $cache.StartsWith("$env:GITHUB_WORKSPACE\", [StringComparison]::OrdinalIgnoreCase)))) {
    throw 'The release cache must be outside the GitHub workspace.'
}

function Invoke-Checked($Command, [string[]]$Arguments) {
    & $Command @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Command failed with exit code $LASTEXITCODE." }
}

Push-Location -LiteralPath $root
$lock = $null
$temporaryKeystore = $null
$temporaryResources = $null
try {
    $head = Invoke-Checked git @('rev-parse', 'HEAD')
    if ($SourceSha -cnotmatch '\A[0-9a-f]{40}\z' -or $head -cne $SourceSha) { throw 'Wrong release checkout.' }
    $version = (Get-Content -LiteralPath VERSION -Raw -Encoding UTF8).Trim()
    if ($version -cnotmatch '\A[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?\z') {
        throw 'Invalid release VERSION.'
    }
    if ($ReleaseTag) {
        if ($ReleaseTag -cne "v$version" -or
            (Invoke-Checked git @('rev-parse', "refs/tags/$ReleaseTag^{commit}")) -cne $SourceSha -or
            (Invoke-Checked git @('cat-file', '-t', "refs/tags/$ReleaseTag")) -cne 'tag') {
            throw 'The annotated release tag must match VERSION and the checked-out commit.'
        }
        $notes = (Invoke-Checked git @('for-each-ref', '--format=%(contents)', "refs/tags/$ReleaseTag")) -join "`n"
    } elseif ($DryRun) {
        $notes = Get-Content -LiteralPath release-notes.md -Raw -Encoding UTF8
    } else {
        throw 'Live releases require an existing annotated v* tag.'
    }
    $protocol = [regex]::Match((Get-Content -LiteralPath server/src/online_server/protocol.rs -Raw),
        '(?m)^pub\(super\) const VERSION: u32 = ([1-9][0-9]*);\r?$')
    if (-not $protocol.Success) { throw 'Could not resolve the server protocol version.' }

    [IO.Directory]::CreateDirectory($cache) | Out-Null
    $lock = [IO.File]::Open((Join-Path $cache 'release.lock'), 'OpenOrCreate', 'ReadWrite', 'None')
    $env:CARGO_TARGET_DIR = Join-Path $cache 'cargo-target'
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static'
    $native = Join-Path $cache 'cmake'
    $env:CARGO_BUILD_JOBS = '2'
    $env:CMAKE_BUILD_PARALLEL_LEVEL = '2'
    $env:VCPKG_MAX_CONCURRENCY = '2'
    if (-not $env:VCPKG_DEFAULT_BINARY_CACHE) { $env:VCPKG_DEFAULT_BINARY_CACHE = Join-Path $cache 'vcpkg-binaries' }
    [IO.Directory]::CreateDirectory($env:VCPKG_DEFAULT_BINARY_CACHE) | Out-Null
    $sdk = $env:ANDROID_HOME
    $buildTools = Join-Path $sdk 'build-tools/36.0.0'
    $ndk = Join-Path $sdk 'ndk/30.0.16248370'
    if ($env:ANDROID_NDK_HOME -and [IO.Path]::GetFullPath($env:ANDROID_NDK_HOME).TrimEnd('\', '/') -ine $ndk) {
        throw "ANDROID_NDK_HOME must point to $ndk."
    }
    $env:ANDROID_NDK = $ndk
    foreach ($file in @((Join-Path $sdk 'platforms/android-37.0/android.jar'),
        (Join-Path $sdk 'cmake/4.1.2/bin/cmake.exe'), (Join-Path $ndk 'source.properties'),
        (Join-Path $buildTools 'apksigner.bat'), (Join-Path $buildTools 'aapt.exe'))) {
        if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { throw "Required Android SDK file is missing: $file" }
    }
    if (-not $env:VCPKG_ROOT) { throw 'Set VCPKG_ROOT to the bootstrapped vcpkg Git checkout.' }
    $env:ANDROID_VCPKG_ROOT = $env:VCPKG_ROOT

    $runId = [guid]::NewGuid().ToString('N')
    $staging = Join-Path $cache "staging/$version-$runId"
    [IO.Directory]::CreateDirectory($staging) | Out-Null
    $temporaryResources = Join-Path $cache "resources-$runId"
    [IO.Directory]::CreateDirectory($temporaryResources) | Out-Null
    $acl = Get-Acl -LiteralPath $temporaryResources
    $acl.SetAccessRuleProtection($true, $false)
    $account = [Security.Principal.WindowsIdentity]::GetCurrent().User
    $inheritance = [Security.AccessControl.InheritanceFlags]::ContainerInherit -bor [Security.AccessControl.InheritanceFlags]::ObjectInherit
    $rule = [Security.AccessControl.FileSystemAccessRule]::new($account, 'FullControl', $inheritance, 'None', 'Allow')
    $acl.SetAccessRule($rule)
    Set-Acl -LiteralPath $temporaryResources -AclObject $acl
    Write-Host "Release staging: $staging"

    if ($IncludeHdTextures) {
        $hdConfig = Get-Content -LiteralPath config/release-hd-source.json -Raw | ConvertFrom-Json -AsHashtable
        $hdSha256 = $hdConfig.sha256
        if ($hdSha256 -cnotmatch '\A[0-9a-f]{64}\z') { throw 'Invalid pinned hd.pak SHA-256.' }
        $hdPak = Join-Path ([IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($ResourceZip))) 'hd.pak'
        if (-not (Test-Path -LiteralPath $hdPak -PathType Leaf)) { throw "Missing Runner HD resource: $hdPak" }
        $stagedHdPak = Join-Path $temporaryResources 'hd.pak'
        [IO.File]::Copy($hdPak, $stagedHdPak)
        if ((Get-FileHash -LiteralPath $stagedHdPak -Algorithm SHA256).Hash -ine $hdSha256) {
            throw "Runner hd.pak SHA-256 mismatch: $hdPak"
        }
    }

    $archive = Get-Content -LiteralPath config/release-chinese-source.json -Raw | ConvertFrom-Json -AsHashtable
    $expected = $archive.archives[$archive.default]
    if ($expected -cnotmatch '\A[0-9a-f]{64}\z' -or $archive.default -cnotmatch '\Azh-CN-[A-Za-z0-9._-]+\.zip\z') {
        throw 'Invalid pinned resource archive configuration.'
    }
    $sourceZip = Join-Path $temporaryResources $archive.default
    if (Test-Path -LiteralPath $ResourceZip) {
        [IO.File]::Copy($ResourceZip, $sourceZip)
    } elseif ($env:RELEASE_RESOURCE_FALLBACK_URL) {
        $uri = [uri]$env:RELEASE_RESOURCE_FALLBACK_URL
        if (-not $uri.IsAbsoluteUri -or $uri.Scheme -ne 'https' -or $uri.UserInfo) { throw 'Resource fallback must be an HTTPS URL.' }
        Invoke-WebRequest -Uri $uri -MaximumRedirection 0 -OutFile $sourceZip -ErrorAction Stop
    } else {
        throw "Missing local resource archive: $ResourceZip. No RELEASE_RESOURCE_FALLBACK_URL is configured."
    }
    if ((Get-FileHash -LiteralPath $sourceZip -Algorithm SHA256).Hash -ine $expected) {
        throw 'The resource archive SHA-256 differs from config/release-chinese-source.json.'
    }

    $certificate = ($env:PVZP_SIGNER_SHA256 -replace '[:-]', '').Trim()
    if ($certificate -notmatch '\A[0-9a-fA-F]{64}\z') { throw 'Set PVZP_SIGNER_SHA256 to the existing APK signer certificate digest.' }
    $signingFields = @('PVZP_KEYSTORE_FILE', 'PVZP_KEYSTORE_PASSWORD', 'PVZP_KEY_ALIAS', 'PVZP_KEY_PASSWORD')
    if ($env:PVZP_KEYSTORE_BASE64) {
        if ($env:PVZ_RELAY_SIGNING_PROPERTIES -or $env:PVZP_KEYSTORE_FILE) { throw 'Choose one Android signing configuration.' }
        $temporaryKeystore = Join-Path $temporaryResources 'release.keystore'
        [IO.File]::WriteAllBytes($temporaryKeystore, [Convert]::FromBase64String($env:PVZP_KEYSTORE_BASE64))
        $env:PVZP_KEYSTORE_FILE = $temporaryKeystore
        Remove-Item Env:PVZP_KEYSTORE_BASE64
    }
    $provided = @($signingFields | Where-Object { [Environment]::GetEnvironmentVariable($_) })
    if ($env:PVZ_RELAY_SIGNING_PROPERTIES) {
        if ($provided.Count -or -not [IO.Path]::IsPathFullyQualified($env:PVZ_RELAY_SIGNING_PROPERTIES) -or
            -not (Test-Path -LiteralPath $env:PVZ_RELAY_SIGNING_PROPERTIES -PathType Leaf)) {
            throw 'Set PVZ_RELAY_SIGNING_PROPERTIES to an existing absolute path without PVZP signing variables.'
        }
    } elseif ($provided.Count -ne $signingFields.Count -or
        -not [IO.Path]::IsPathFullyQualified($env:PVZP_KEYSTORE_FILE) -or
        -not (Test-Path -LiteralPath $env:PVZP_KEYSTORE_FILE -PathType Leaf)) {
        throw 'Provide a complete Android signing configuration with an absolute keystore path.'
    }

    $source = Join-Path $temporaryResources 'source'
    $resources = Join-Path $temporaryResources 'generated'
    $venv = Join-Path $cache 'font-tools'
    $python = Join-Path $venv 'Scripts/python.exe'
    if (-not (Test-Path -LiteralPath $python -PathType Leaf)) { Invoke-Checked python @('-m', 'venv', $venv) }
    Invoke-Checked $python @('-m', 'pip', 'install', '--disable-pip-version-check', '--only-binary=:all:', 'Pillow>=12.0.0,<13')
    $packageTool = Join-Path $PSScriptRoot 'Package-Release-Mirror.py'
    Invoke-Checked $python @($packageTool, 'extract-source', $sourceZip, $source)
    Invoke-Checked $python @((Join-Path $PSScriptRoot 'Prepare-Steam-Chinese.py'), $source,
        (Join-Path $source 'font.ttf'), '--output', $resources)
    if ($IncludeHdTextures) {
        Move-Item -LiteralPath $stagedHdPak -Destination (Join-Path $resources 'hd.pak')
    }
    & (Join-Path $PSScriptRoot 'Build-Release.ps1') -PreparedResources $resources -StagingDirectory $staging `
        -NativeBuildRoot $native -Python $python -IncludeHdTextures:$IncludeHdTextures

    $apk = Join-Path $staging 'pvz-relay-android-arm64-v8a-full.apk'
    if ($IncludeHdTextures) {
        $windowsZip = Join-Path $staging 'pvz-relay-windows-x64-full.zip'
        Invoke-Checked $python @($packageTool, 'check-hd-release', $windowsZip, $apk, $hdSha256)
        Write-Output "Verified hd.pak SHA-256 in Windows ZIP and Android APK: $hdSha256"
    } else {
        Invoke-Checked $python @($packageTool, 'check-android', $apk)
    }
    $signing = Invoke-Checked (Join-Path $buildTools 'apksigner.bat') @('verify', '--print-certs', $apk)
    $signers = @($signing | ForEach-Object {
        if ($_ -match '^Signer #\d+ certificate SHA-256 digest: ([a-f0-9]{64})$') { $Matches[1] }
    })
    if ($signers.Count -ne 1 -or $signers[0] -ine $certificate) { throw 'APK signer differs from the configured certificate.' }
    $badging = Invoke-Checked (Join-Path $buildTools 'aapt.exe') @('dump', 'badging', $apk)
    if (-not ($badging -match ("^package: name='io\.github\.shuying\.pvzrelay' versionCode='[1-9][0-9]*' versionName='" + [regex]::Escape($version) + "'")) -or
        -not ($badging -match "^native-code: 'arm64-v8a'\s*$")) {
        throw 'Unexpected APK application ID, version or ABI.'
    }
    if ($temporaryKeystore) {
        [IO.File]::Delete($temporaryKeystore)
        $temporaryKeystore = $null
        Remove-Item Env:PVZP_KEYSTORE_FILE
    }
    & (Join-Path $PSScriptRoot 'Publish-Release-Mirror.ps1') -StagingDirectory $staging -Version $version `
        -Protocol ([uint32]$protocol.Groups[1].Value) -Changelog $notes -SourceSha $SourceSha `
        -DryRun:$DryRun -SyncGameConfig:$SyncGameConfig -ReleasesDir $ReleasesDir -ServerDir $ServerDir -ServiceName $ServiceName
} finally {
    try {
        if ($temporaryKeystore -and [IO.File]::Exists($temporaryKeystore)) { [IO.File]::Delete($temporaryKeystore) }
        if ($temporaryResources -and [IO.Directory]::Exists($temporaryResources)) {
            $resolved = (Resolve-Path -LiteralPath $temporaryResources).Path
            if ([IO.Path]::GetDirectoryName($resolved) -ine $cache -or [IO.Path]::GetFileName($resolved) -cne "resources-$runId") {
                throw "Unexpected temporary resource directory: $resolved"
            }
            [IO.Directory]::Delete($resolved, $true)
        }
    } catch {
        Write-Warning "Could not clean temporary release inputs: $_"
    } finally {
        if ($lock) { $lock.Dispose() }
        Pop-Location
    }
}
