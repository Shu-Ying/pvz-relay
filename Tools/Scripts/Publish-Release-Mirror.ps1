[CmdletBinding(DefaultParameterSetName = 'Activate')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Stage')][switch]$Stage,
    [Parameter(Mandatory, ParameterSetName = 'Activate')][string]$Version,
    [Parameter(Mandatory, ParameterSetName = 'Activate')][string]$ReleasesDir,
    [Parameter(Mandatory, ParameterSetName = 'Activate')][string]$VersionPath,
    [Parameter(Mandatory, ParameterSetName = 'Activate')][string]$ExpectedCurrent,
    [Parameter(Mandatory, ParameterSetName = 'Activate')][switch]$VerifiedWindowsAndroid
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$origin = 'https://pvz.diuse.work'
$versionPattern = '\A[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?\z'
$windowsName = 'pvz-relay-windows-x64-full.zip'
$androidName = 'pvz-relay-android-arm64-v8a-full.apk'
$serverName = 'pvz-relay-server-windows-x64.exe'
$linuxServerName = 'pvz-relay-server-linux-x64'
$provenanceName = 'mirror-provenance.json'

function Read-JsonFile([string]$Path) {
    Get-Content -LiteralPath $Path -Encoding UTF8 -Raw | ConvertFrom-Json
}

function Assert-Hash([string]$Path, [string]$Expected) {
    if ($Expected -cnotmatch '\A[0-9a-f]{64}\z' -or
        -not (Test-Path -LiteralPath $Path -PathType Leaf) -or
        (Get-Item -LiteralPath $Path).Length -eq 0) {
        throw "Missing file or invalid SHA-256: $Path"
    }
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant() -cne $Expected) {
        throw "SHA-256 mismatch: $Path"
    }
}

function Read-Manifest([string]$Path) {
    if ((Get-Item -LiteralPath $Path).Length -gt 65536) {
        throw "Manifest exceeds 64 KiB: $Path"
    }
    $manifest = Read-JsonFile $Path
    if ($manifest.latest_version -cne $Version -or $manifest.changelog -isnot [string] -or
        ($manifest.min_protocol -isnot [int] -and $manifest.min_protocol -isnot [long]) -or
        $manifest.min_protocol -lt 1 -or $manifest.min_protocol -gt [uint32]::MaxValue) {
        throw "Invalid candidate manifest: $Path"
    }
    foreach ($platform in @('windows', 'android')) {
        $name = if ($platform -eq 'windows') { $windowsName } else { $androidName }
        $entry = $manifest.$platform
        if ($entry.sha256 -cnotmatch '\A[0-9a-f]{64}\z' -or
            $entry.url -cne "$origin/releases/$Version/$($entry.sha256)/$name") {
            throw "Invalid $platform asset in $Path"
        }
    }
    $manifest
}

function Get-ManifestFields($Manifest) {
    [ordered]@{
        latest_version = $Manifest.latest_version
        min_protocol = $Manifest.min_protocol
        changelog = $Manifest.changelog
        windows = [ordered]@{ url = $Manifest.windows.url; sha256 = $Manifest.windows.sha256 }
        android = [ordered]@{ url = $Manifest.android.url; sha256 = $Manifest.android.sha256 }
    } | ConvertTo-Json -Depth 3 -Compress
}

function Read-Provenance([string]$Directory, $Manifest) {
    $provenance = Read-JsonFile (Join-Path $Directory $provenanceName)
    if ($provenance.version -cne $Version -or $provenance.protocol -cne $Manifest.min_protocol -or
        $provenance.commit -cnotmatch '\A[0-9a-f]{40}\z' -or
        $provenance.assets.$windowsName -cne $Manifest.windows.sha256 -or
        $provenance.assets.$androidName -cne $Manifest.android.sha256) {
        throw "Provenance does not match the candidate: $Directory"
    }
    Assert-Hash (Join-Path $Directory $serverName) $provenance.assets.$serverName
    if ($Stage -or $provenance.assets.PSObject.Properties[$linuxServerName]) {
        Assert-Hash (Join-Path $Directory $linuxServerName) $provenance.assets.$linuxServerName
    }
    $provenance
}

function Publish-File([string]$Source, [string]$RelativePath, [string]$Expected) {
    $destination = Join-Path $ReleasesDir $RelativePath
    if (-not [IO.File]::Exists($destination)) {
        $directory = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($destination))
        $temporary = Join-Path $directory.FullName ('.upload-' + [guid]::NewGuid().ToString('N'))
        try {
            [IO.File]::Copy($Source, $temporary)
            Assert-Hash $temporary $Expected
            [IO.File]::Move($temporary, $destination)
        } finally {
            [IO.File]::Delete($temporary)
        }
    } else {
        Assert-Hash $destination $Expected
    }
}

function Read-WebJson($Response) {
    [Text.Encoding]::UTF8.GetString($Response.RawContentStream.ToArray()) | ConvertFrom-Json
}

function Assert-PublicManifest($Expected, [uint32]$Protocol) {
    $expectMissing = $null -eq $Expected -or $Expected.min_protocol -gt $Protocol
    try {
        $response = Invoke-WebRequest -Uri "$origin/version.json" -UseBasicParsing -MaximumRedirection 0 `
            -TimeoutSec 15 -Headers @{ 'Cache-Control' = 'no-cache' }
    } catch {
        if ($expectMissing -and $_.Exception.Response -and [int]$_.Exception.Response.StatusCode -eq 404) {
            return
        }
        throw
    }
    if ($expectMissing -or $response.StatusCode -ne 200 -or
        (Get-ManifestFields (Read-WebJson $response)) -cne (Get-ManifestFields $Expected)) {
        throw 'Public /version.json differs from the expected manifest. Check version_file and the proxy route.'
    }
}

if ($Stage) {
    $settings = Read-JsonFile (Join-Path $PSScriptRoot 'deploy.json')
    $Version = $settings.version
    $ReleasesDir = $settings.releases_dir
    $VersionPath = $settings.version_path
}
if ($Version -cnotmatch $versionPattern) { throw 'Expected a release version such as 1.0.3 or 1.0.3-rc.1.' }
if ($ReleasesDir -notmatch '^[A-Z]:[\\/]' -or $VersionPath -notmatch '^[A-Z]:[\\/]') {
    throw 'Mirror and manifest paths must be absolute Windows drive paths.'
}
$ReleasesDir = [IO.Path]::GetFullPath($ReleasesDir)
$VersionPath = [IO.Path]::GetFullPath($VersionPath)
$stateDir = [IO.Path]::GetDirectoryName($VersionPath)
$channel = if ($Version.Contains('-')) { 'rc' } else { 'stable' }
$candidateRoot = Join-Path $stateDir "releases\$channel"
$candidate = Join-Path $candidateRoot $Version

$lock = $null
$lockPath = Join-Path ([IO.Directory]::CreateDirectory($stateDir).FullName) 'release.lock'
for ($attempt = 0; $attempt -lt 60; $attempt++) {
    try {
        $lock = [IO.File]::Open($lockPath, 'OpenOrCreate', 'ReadWrite', 'None')
        break
    } catch [IO.IOException] {
        if (($_.Exception.GetBaseException().HResult -band 0xffff) -ne 32 -or $attempt -eq 59) { throw }
        Start-Sleep -Seconds 1
    }
}

try {
    $source = if ($Stage) { $PSScriptRoot } else { $candidate }
    if ($Stage -and $settings.assemble_windows -eq $true) {
        $python = Get-Command python.exe -CommandType Application -ErrorAction Stop
        & $python.Source (Join-Path $source 'Package-Release-Mirror.py') assemble-windows $source
        if ($LASTEXITCODE -ne 0) {
            throw "Windows package assembly failed (Python exit code $LASTEXITCODE)."
        }
    }
    $manifestPath = Join-Path $source 'version.json'
    $manifest = Read-Manifest $manifestPath
    $provenance = Read-Provenance $source $manifest
    $windowsPath = Join-Path $Version "$($manifest.windows.sha256)\$windowsName"
    $androidPath = Join-Path $Version "$($manifest.android.sha256)\$androidName"

    if ($Stage) {
        $windowsSource = Join-Path $source $windowsName
        $androidSource = Join-Path $source $androidName
        Assert-Hash $windowsSource $manifest.windows.sha256
        Assert-Hash $androidSource $manifest.android.sha256
        if ([IO.Directory]::Exists($candidate)) {
            $stagedManifest = Read-Manifest (Join-Path $candidate 'version.json')
            $stagedProvenance = Read-Provenance $candidate $stagedManifest
            if ((Get-ManifestFields $stagedManifest) -cne (Get-ManifestFields $manifest) -or
                $stagedProvenance.commit -cne $provenance.commit -or
                $stagedProvenance.assets.$serverName -cne $provenance.assets.$serverName -or
                $stagedProvenance.assets.$linuxServerName -cne $provenance.assets.$linuxServerName) {
                throw "Existing candidate differs: $candidate"
            }
        }
        Publish-File $windowsSource $windowsPath $manifest.windows.sha256
        Publish-File $androidSource $androidPath $manifest.android.sha256
        if (-not [IO.Directory]::Exists($candidate)) {
            $pending = Join-Path $candidateRoot ('.incoming-' + [guid]::NewGuid().ToString('N'))
            [IO.Directory]::CreateDirectory($pending) | Out-Null
            try {
                foreach ($name in @('version.json', $provenanceName, $serverName, $linuxServerName)) {
                    [IO.File]::Copy((Join-Path $source $name), (Join-Path $pending $name))
                }
                Assert-Hash (Join-Path $pending $serverName) $provenance.assets.$serverName
                Assert-Hash (Join-Path $pending $linuxServerName) $provenance.assets.$linuxServerName
                [IO.File]::WriteAllText((Join-Path $pending 'server.sha256'), $provenance.assets.$serverName + "`n")
                [IO.Directory]::Move($pending, $candidate)
            } finally {
                if ([IO.Directory]::Exists($pending)) {
                    foreach ($name in @('version.json', $provenanceName, $serverName, $linuxServerName, 'server.sha256')) {
                        [IO.File]::Delete((Join-Path $pending $name))
                    }
                    [IO.Directory]::Delete($pending)
                }
            }
        }
        Write-Output "Staged $channel release $Version at $candidate"
        return
    }

    if ($channel -ne 'stable' -or -not $VerifiedWindowsAndroid) {
        throw 'Activate a stable release after verifying Windows and Android room play.'
    }
    if ($ExpectedCurrent -cne 'none' -and $ExpectedCurrent -cnotmatch $versionPattern) {
        throw 'Provide the expected current manifest version or none.'
    }
    $currentManifest = $null
    $currentVersion = 'none'
    if ([IO.File]::Exists($VersionPath)) {
        $currentManifest = Read-JsonFile $VersionPath
        $currentVersion = $currentManifest.latest_version
    }
    if ($currentVersion -cne $ExpectedCurrent -and $currentVersion -cne $Version) {
        throw "Unexpected active manifest version: $currentVersion"
    }
    Assert-Hash (Join-Path $ReleasesDir $windowsPath) $manifest.windows.sha256
    Assert-Hash (Join-Path $ReleasesDir $androidPath) $manifest.android.sha256

    $transaction = Join-Path $stateDir ('.activate-' + [guid]::NewGuid().ToString('N'))
    [IO.Directory]::CreateDirectory($transaction) | Out-Null
    $download = Join-Path $transaction 'download'
    $next = Join-Path $transaction 'next'
    $previous = Join-Path $transaction 'previous'
    $failed = Join-Path $transaction 'failed'
    try {
        foreach ($asset in @($manifest.windows, $manifest.android)) {
            Invoke-WebRequest -Uri $asset.url -UseBasicParsing -MaximumRedirection 0 -TimeoutSec 600 -OutFile $download
            Assert-Hash $download $asset.sha256
            [IO.File]::Delete($download)
        }
        $response = Invoke-WebRequest -Uri "$origin/health" -UseBasicParsing -MaximumRedirection 0 -TimeoutSec 15
        $health = Read-WebJson $response
        if ($response.StatusCode -ne 200 -or $health.status -cne 'ok' -or
            $health.release_version -cne $Version -or $health.protocol_version -ne $manifest.min_protocol) {
            throw "Public /health is not serving $Version with protocol $($manifest.min_protocol)."
        }
        Assert-PublicManifest $currentManifest $manifest.min_protocol
        [IO.File]::Copy($manifestPath, $next)
        if ($null -eq $currentManifest) {
            [IO.File]::Move($next, $VersionPath)
        } else {
            [IO.File]::Replace($next, $VersionPath, $previous)
        }
        try {
            Assert-PublicManifest $manifest $manifest.min_protocol
        } catch {
            try {
                if ($null -eq $currentManifest) {
                    [IO.File]::Delete($VersionPath)
                } else {
                    [IO.File]::Replace($previous, $VersionPath, $failed)
                }
            } catch {
                throw "Could not restore the previous manifest. Check $transaction. $_"
            }
            throw "Public /version.json did not serve the candidate. Restored the previous state. $_"
        }
        [IO.File]::Delete($previous)
        Write-Output "Activated stable release $Version with protocol $($manifest.min_protocol)"
    } finally {
        foreach ($file in @($download, $next, $failed)) { [IO.File]::Delete($file) }
        if (-not [IO.File]::Exists($previous)) { [IO.Directory]::Delete($transaction) }
    }
} finally {
    $lock.Dispose()
}
