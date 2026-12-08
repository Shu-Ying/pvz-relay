[CmdletBinding(DefaultParameterSetName = 'Activate')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Stage')][switch]$Stage,
    [Parameter(ParameterSetName = 'Stage')][switch]$AutoActivate,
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

function Save-PublicAsset([uri]$Uri, [string]$Path) {
    for ($redirects = 0; $redirects -le 2; $redirects++) {
        if ($Uri.Scheme -ne 'https' -or $Uri.Host -ine 'pvz.diuse.work' -or
            -not $Uri.IsDefaultPort -or $Uri.UserInfo) {
            throw "Release download must stay on $origin."
        }
        # Inspect Location before sending a request to the next hop.
        $request = [Net.WebRequest]::CreateHttp($Uri)
        $request.AllowAutoRedirect = $false
        $request.Timeout = 600000
        $request.ReadWriteTimeout = 600000
        $response = $request.GetResponse()
        try {
            $status = [int]$response.StatusCode
            if ($status -eq 200 -and $response.ResponseUri.Host -ieq 'pvz.diuse.work') {
                $output = [IO.File]::Open($Path, 'CreateNew', 'Write', 'None')
                try { $response.GetResponseStream().CopyTo($output) } finally { $output.Dispose() }
                return
            }
            $location = $response.Headers['Location']
            if ($status -notin @(301, 302, 303, 307, 308) -or -not $location -or $redirects -eq 2) {
                throw "Unexpected HTTP $status or too many redirects downloading $Uri."
            }
            $Uri = [uri]::new($Uri, $location)
        } finally {
            $response.Dispose()
        }
    }
}

function Assert-PublicHealth([uint32]$Protocol, [int]$Timeout) {
    $response = Invoke-WebRequest -Uri "$origin/health" -UseBasicParsing -MaximumRedirection 0 `
        -TimeoutSec $Timeout -Headers @{ 'Cache-Control' = 'no-cache' }
    $health = Read-WebJson $response
    if ($response.StatusCode -ne 200 -or $health.status -cne 'ok' -or
        $health.release_version -cne $Version -or $health.protocol_version -ne $Protocol) {
        throw "Public /health is not serving $Version with protocol $Protocol."
    }
}

function Wait-PublicHealth([uint32]$Protocol) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
        try {
            $timeout = [Math]::Max(1, [Math]::Min(5, 30 - [int]$timer.Elapsed.TotalSeconds))
            Assert-PublicHealth $Protocol $timeout
            return
        } catch {
            $lastError = $_
        }
        if ($timer.Elapsed.TotalSeconds -lt 30) { Start-Sleep -Seconds 1 }
    } while ($timer.Elapsed.TotalSeconds -lt 30)
    throw "Public /health did not become ready within 30 seconds. $lastError"
}

function Stop-RelayService([string]$Name) {
    $service = Get-Service -Name $Name
    if ($service.Status -notin @('Stopped', 'StopPending')) { Stop-Service -Name $Name -NoWait }
    $service.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
}

function Wait-ExecutableUnlock([string]$Path) {
    for ($attempt = 0; $attempt -lt 30; $attempt++) {
        try {
            $handle = [IO.File]::Open($Path, 'Open', 'ReadWrite', 'None')
            $handle.Dispose()
            return
        } catch [IO.IOException] {
            $code = $_.Exception.GetBaseException().HResult -band 0xffff
            if ($code -notin @(32, 33) -or $attempt -eq 29) { throw }
            Start-Sleep -Milliseconds 500
        }
    }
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

$transaction = $null
$serverIncoming = $null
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
        if (-not $AutoActivate -or $channel -ne 'stable') { return }
        if ([string]::IsNullOrWhiteSpace($settings.server_service) -or
            [string]::IsNullOrWhiteSpace($settings.server_exe_path)) {
            Write-Output 'Auto-activation skipped. Configure both server_service and server_exe_path.'
            return
        }
    }

    $currentManifest = $null
    $currentVersion = 'none'
    $hadManifest = [IO.File]::Exists($VersionPath)
    if ($hadManifest) {
        $currentManifest = Read-JsonFile $VersionPath
        $currentVersion = $currentManifest.latest_version
    }
    if ($AutoActivate) {
        if ($hadManifest) {
            if ($currentVersion -isnot [string] -or $currentVersion -cnotmatch $versionPattern) {
                throw 'Invalid current latest_version.'
            }
            if ([version]$Version -lt [version]($currentVersion.Split('-')[0])) {
                Write-Warning "Auto-activation skipped. $Version is older than the active release $currentVersion."
                return
            }
        }
        $serverService = $settings.server_service
        $configuredExe = $settings.server_exe_path
        if ($serverService -isnot [string] -or [Management.Automation.WildcardPattern]::ContainsWildcardCharacters($serverService)) {
            throw 'server_service must be an exact Windows service name.'
        }
        if ($configuredExe -isnot [string] -or $configuredExe -notmatch '\A[A-Z]:[\\/]' -or
            $configuredExe.Substring(2) -match '[<>:"|?*\x00-\x1f]' -or
            $configuredExe -notmatch '\.exe\z') {
            throw 'server_exe_path must be an absolute Windows drive path to an .exe file.'
        }
        $serverExe = [IO.Path]::GetFullPath($configuredExe)
        if (-not [IO.File]::Exists($serverExe)) { throw "Online server executable was not found: $serverExe" }
        $serverBackup = "$serverExe.bak"
        if (Test-Path -LiteralPath $serverBackup) { throw "Resolve the existing server backup before publishing: $serverBackup" }
        $serverIncoming = "$serverExe.$([guid]::NewGuid().ToString('N')).incoming"
    } else {
        if ($channel -ne 'stable' -or -not $VerifiedWindowsAndroid) {
            throw 'Activate a stable release after verifying Windows and Android room play.'
        }
        if ($ExpectedCurrent -cne 'none' -and $ExpectedCurrent -cnotmatch $versionPattern) {
            throw 'Provide the expected current manifest version or none.'
        }
        if ($currentVersion -cne $ExpectedCurrent -and $currentVersion -cne $Version) {
            throw "Unexpected active manifest version: $currentVersion"
        }
    }
    Assert-Hash (Join-Path $ReleasesDir $windowsPath) $manifest.windows.sha256
    Assert-Hash (Join-Path $ReleasesDir $androidPath) $manifest.android.sha256

    $transaction = Join-Path $stateDir ('.activate-' + [guid]::NewGuid().ToString('N'))
    [IO.Directory]::CreateDirectory($transaction) | Out-Null
    $download = Join-Path $transaction 'download'
    $next = Join-Path $transaction 'next'
    $previous = Join-Path $transaction 'previous'
    $failed = Join-Path $transaction 'failed'
    $serviceTouched = $false
    $manifestInstalled = $false
    try {
        foreach ($asset in @($manifest.windows, $manifest.android)) {
            Save-PublicAsset $asset.url $download
            Assert-Hash $download $asset.sha256
            [IO.File]::Delete($download)
        }
        [IO.File]::Copy($manifestPath, $next)
        if ($AutoActivate) {
            $candidateServer = Join-Path $candidate $serverName
            $serverHash = $provenance.assets.$serverName
            Assert-Hash $candidateServer $serverHash
            [IO.File]::Copy($candidateServer, $serverIncoming)
            Assert-Hash $serverIncoming $serverHash
            $serviceTouched = $true
            Stop-RelayService $serverService
            Wait-ExecutableUnlock $serverExe
            [IO.File]::Replace($serverIncoming, $serverExe, $serverBackup)
            Start-Service -Name $serverService
            Wait-PublicHealth $manifest.min_protocol
        } else {
            Assert-PublicHealth $manifest.min_protocol 15
        }
        Assert-PublicManifest $currentManifest $manifest.min_protocol
        if ($hadManifest) {
            [IO.File]::Replace($next, $VersionPath, $previous)
        } else {
            [IO.File]::Move($next, $VersionPath)
        }
        $manifestInstalled = $true
        Assert-PublicManifest $manifest $manifest.min_protocol
    } catch {
        $activationError = $_
        $rollbackErrors = @()
        if ($manifestInstalled -or [IO.File]::Exists($previous)) {
            try {
                if ($hadManifest -and [IO.File]::Exists($VersionPath)) {
                    [IO.File]::Replace($previous, $VersionPath, $failed)
                } elseif ($hadManifest) {
                    [IO.File]::Move($previous, $VersionPath)
                } else {
                    [IO.File]::Delete($VersionPath)
                }
                Write-Output 'Restored the previous manifest state.'
            } catch {
                $rollbackErrors += "Could not restore the manifest. Check $transaction. $_"
            }
        }
        if ($serviceTouched) {
            try {
                if ([IO.File]::Exists($serverBackup)) {
                    Stop-RelayService $serverService
                    if ([IO.File]::Exists($serverExe)) {
                        Wait-ExecutableUnlock $serverExe
                        [IO.File]::Replace($serverBackup, $serverExe, [System.Management.Automation.Language.NullString]::Value)
                    } else {
                        [IO.File]::Move($serverBackup, $serverExe)
                    }
                } else {
                    $service = Get-Service -Name $serverService
                    if ($service.Status -eq 'StopPending') {
                        $service.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
                    }
                }
                Start-Service -Name $serverService
                (Get-Service -Name $serverService).WaitForStatus('Running', [TimeSpan]::FromSeconds(30))
                Write-Output "Restored the previous executable and started $serverService."
            } catch {
                $rollbackErrors += "Could not recover $serverService. Check $serverExe and $serverBackup. $_"
            }
        }
        if ($rollbackErrors.Count) { throw "Activation failed. $activationError $($rollbackErrors -join ' ')" }
        throw
    }
    $backups = @($previous)
    if ($AutoActivate) { $backups += $serverBackup }
    foreach ($backup in $backups) {
        try { [IO.File]::Delete($backup) } catch { Write-Warning "Could not remove backup ${backup}. $_" }
    }
    Write-Output "Activated stable release $Version with protocol $($manifest.min_protocol)"
} finally {
    try {
        if ($serverIncoming) { [IO.File]::Delete($serverIncoming) }
        if ($transaction -and [IO.Directory]::Exists($transaction)) {
            foreach ($file in @($download, $next, $failed)) { [IO.File]::Delete($file) }
            if (-not [IO.File]::Exists($previous)) { [IO.Directory]::Delete($transaction) }
        }
    } catch {
        Write-Warning "Could not remove temporary activation files. $_"
    } finally {
        $lock.Dispose()
    }
}
