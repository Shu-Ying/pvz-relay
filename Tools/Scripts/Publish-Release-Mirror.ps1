#Requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$StagingDirectory,
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][uint32]$Protocol,
    [Parameter(Mandatory)][AllowEmptyString()][string]$Changelog,
    [Parameter(Mandatory)][string]$SourceSha,
    [bool]$DryRun = $true,
    [bool]$SyncGameConfig = $true,
    [Parameter(Mandatory)][string]$ReleasesDir,
    [Parameter(Mandatory)][string]$ServerDir,
    [Parameter(Mandatory)][string]$ServiceName
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$origin = 'https://pvz.diuse.work'
$versionPattern = '\A[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?\z'
$windowsName = 'pvz-relay-windows-x64-full.zip'
$androidName = 'pvz-relay-android-arm64-v8a-full.apk'
$serverName = 'pvz-relay-server-windows-x64.exe'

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

function Get-PublicHealth([int]$Timeout) {
    $response = Invoke-WebRequest -Uri "$origin/health" -UseBasicParsing -MaximumRedirection 0 `
        -TimeoutSec $Timeout -Headers @{ 'Cache-Control' = 'no-cache' }
    $health = Read-WebJson $response
    if ($response.StatusCode -ne 200 -or $health.status -cne 'ok' -or $health.protocol_version -lt 1) {
        throw 'Public /health is not healthy.'
    }
    $health
}

function Wait-PublicHealth([uint32]$Protocol, $ExpectedVersion) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
        try {
            $timeout = [Math]::Max(1, [Math]::Min(5, 30 - [int]$timer.Elapsed.TotalSeconds))
            $health = Get-PublicHealth $timeout
            if ($health.release_version -cne $ExpectedVersion -or $health.protocol_version -ne $Protocol) {
                throw "Public /health is not serving $ExpectedVersion with protocol $Protocol."
            }
            return
        } catch {
            $lastError = $_
        }
        if ($timer.Elapsed.TotalSeconds -lt 30) { Start-Sleep -Seconds 1 }
    } while ($timer.Elapsed.TotalSeconds -lt 30)
    throw "Public /health did not become ready within 30 seconds. $lastError"
}

function Assert-PublicDownload([string]$Url, [long]$Length) {
    $response = Invoke-WebRequest -Uri $Url -Method Head -MaximumRedirection 0 -TimeoutSec 20 `
        -Headers @{ 'Accept-Encoding' = 'identity' }
    $size = @($response.Headers['Content-Length']) -join ''
    if ($response.StatusCode -ne 200 -or $size -cnotmatch '\A[0-9]+\z' -or [long]$size -ne $Length) {
        throw "Public asset is unavailable or its length differs from staging: $Url"
    }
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

function Wait-ServerExit([string]$Path) {
    $name = [IO.Path]::GetFileName($Path)
    for ($attempt = 0; $attempt -lt 30; $attempt++) {
        $running = Get-CimInstance Win32_Process -Filter "Name = '$name'" | Where-Object {
            -not $_.ExecutablePath -or $_.ExecutablePath -ieq $Path
        }
        if (-not $running) {
            Wait-ExecutableUnlock $Path
            return
        }
        Start-Sleep -Seconds 1
    }
    throw "The server process at '$Path' did not exit."
}

function Install-PendingFile([string]$Pending, [string]$Destination) {
    if ([IO.File]::Exists($Destination)) {
        [IO.File]::Replace($Pending, $Destination, [Management.Automation.Language.NullString]::Value)
    } else {
        [IO.File]::Move($Pending, $Destination)
    }
}

function Restore-PreviousFile($File) {
    if ($File.HadFile) {
        [IO.File]::Copy($File.Backup, $File.Pending, $true)
        Install-PendingFile $File.Pending $File.Destination
    } else {
        [IO.File]::Delete($File.Destination)
    }
}

function Write-ReleaseJson([string]$Path, $Document) {
    $text = ($Document | ConvertTo-Json -Depth 5) + "`n"
    [IO.File]::WriteAllText($Path, $text, [Text.UTF8Encoding]::new($false))
}

if ($Version -cnotmatch $versionPattern -or $SourceSha -cnotmatch '\A[0-9a-f]{40}\z' -or $Protocol -eq 0) {
    throw 'Invalid release version, protocol or source commit.'
}

$assets = [ordered]@{}
foreach ($name in @($windowsName, $androidName, $serverName, 'game_config.json')) {
    $path = Join-Path $StagingDirectory $name
    if ((Get-Item -LiteralPath $path).Length -eq 0) { throw "Empty release file: $path" }
    $assets[$name] = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
}

$notes = [regex]::Match($Changelog, '\A(?:[\uD800-\uDBFF][\uDC00-\uDFFF]|[\s\S]){0,8000}').Value
$manifest = [ordered]@{
    latest_version = $Version
    min_protocol = $Protocol
    changelog = $notes
    windows = [ordered]@{ url = "$origin/releases/$Version/$($assets[$windowsName])/$windowsName"; sha256 = $assets[$windowsName] }
    android = [ordered]@{ url = "$origin/releases/$Version/$($assets[$androidName])/$androidName"; sha256 = $assets[$androidName] }
}
$stagedManifest = Join-Path $StagingDirectory 'version.json'
Write-ReleaseJson $stagedManifest $manifest
$manifest = Read-Manifest $stagedManifest
Write-ReleaseJson (Join-Path $StagingDirectory 'mirror-provenance.json') ([ordered]@{
    commit = $SourceSha; version = $Version; protocol = $Protocol; assets = $assets
})
Write-Host "Windows SHA-256: $($manifest.windows.sha256)"
Write-Host "Android SHA-256: $($manifest.android.sha256)"
Write-Host "Staged manifest: $stagedManifest"
if ($DryRun) { return }

$ReleasesDir = [IO.Path]::GetFullPath($ReleasesDir)
$ServerDir = [IO.Path]::GetFullPath($ServerDir)
$serverExe = Join-Path $ServerDir 'pvz-relay-server.exe'
$configPath = Join-Path $ServerDir 'game_config.json'
$versionPath = Join-Path $ReleasesDir 'version.json'
if (-not [IO.File]::Exists($serverExe)) { throw "The deployed server executable is missing: $serverExe" }
if ([Management.Automation.WildcardPattern]::ContainsWildcardCharacters($ServiceName)) { throw 'An exact service name is required.' }
$service = Get-Service -Name $ServiceName -ErrorAction Stop
$oldManifest = if ([IO.File]::Exists($versionPath)) { Read-JsonFile $versionPath }
if ($oldManifest) {
    $oldVersion = $oldManifest.latest_version
    if ($oldVersion -cnotmatch $versionPattern) { throw 'The existing manifest has an invalid version.' }
    $oldBase = [version]($oldVersion.Split('-')[0])
    $newBase = [version]($Version.Split('-')[0])
    if ($newBase -lt $oldBase -or ($newBase -eq $oldBase -and $Version.Contains('-') -and -not $oldVersion.Contains('-'))) {
        throw "Release $Version would replace the active $oldVersion with an older version."
    }
}
$oldHealth = if ($service.Status -eq 'Running') { Get-PublicHealth 15 }
if ($oldHealth) { Assert-PublicManifest $oldManifest $oldHealth.protocol_version }

Publish-File (Join-Path $StagingDirectory $windowsName) "$Version/$($manifest.windows.sha256)/$windowsName" $manifest.windows.sha256
Publish-File (Join-Path $StagingDirectory $androidName) "$Version/$($manifest.android.sha256)/$androidName" $manifest.android.sha256
Assert-PublicDownload $manifest.windows.url (Get-Item -LiteralPath (Join-Path $StagingDirectory $windowsName)).Length
Assert-PublicDownload $manifest.android.url (Get-Item -LiteralPath (Join-Path $StagingDirectory $androidName)).Length

$stamp = Get-Date -Format 'yyyyMMdd_HHmmss_fff'
$id = [guid]::NewGuid().ToString('N')
$files = @(
    @{ Name = $serverName; Destination = $serverExe; Hash = $assets[$serverName] }
    if ($SyncGameConfig) { @{ Name = 'game_config.json'; Destination = $configPath; Hash = $assets['game_config.json'] } }
    @{ Name = 'version.json'; Destination = $versionPath; Hash = (Get-FileHash -LiteralPath $stagedManifest -Algorithm SHA256).Hash.ToLowerInvariant() }
)
$touchedService = $false
$installed = [Collections.Generic.List[hashtable]]::new()
try {
    foreach ($file in $files) {
        $file.Pending = "$($file.Destination).$id.tmp"
        $file.Backup = "$($file.Destination).bak_$stamp"
        $file.HadFile = [IO.File]::Exists($file.Destination)
        [IO.File]::Copy((Join-Path $StagingDirectory $file.Name), $file.Pending)
        Assert-Hash $file.Pending $file.Hash
    }
    # Stage and hash the new files before taking the service offline.
    $touchedService = $true
    Stop-RelayService $ServiceName
    Wait-ServerExit $serverExe
    foreach ($file in $files | Where-Object { $_.Name -ne 'version.json' }) {
        if ($file.HadFile) { [IO.File]::Copy($file.Destination, $file.Backup) }
        Install-PendingFile $file.Pending $file.Destination
        $installed.Add($file)
    }
    Start-Service -Name $ServiceName
    (Get-Service -Name $ServiceName).WaitForStatus('Running', [TimeSpan]::FromSeconds(30))
    Wait-PublicHealth $Protocol $Version

    $manifestFile = $files[-1]
    if ($manifestFile.HadFile) { [IO.File]::Copy($versionPath, $manifestFile.Backup) }
    Install-PendingFile $manifestFile.Pending $manifestFile.Destination
    $installed.Add($manifestFile)
    Assert-PublicManifest $manifest $Protocol
} catch {
    $deploymentError = $_
    $rollbackErrors = [Collections.Generic.List[string]]::new()
    $stopped = $false
    if ($touchedService) {
        try {
            Stop-RelayService $ServiceName
            Wait-ServerExit $serverExe
            $stopped = $true
        } catch { $rollbackErrors.Add("Could not stop the service for rollback: $_") }
    }
    for ($index = $installed.Count - 1; $index -ge 0; $index--) {
        $file = $installed[$index]
        try {
            if ($file.Name -eq 'version.json' -or $stopped) { Restore-PreviousFile $file }
        } catch { $rollbackErrors.Add("Could not restore '$($file.Destination)' from '$($file.Backup)': $_") }
    }
    if ($stopped) {
        try {
            Start-Service -Name $ServiceName
            (Get-Service -Name $ServiceName).WaitForStatus('Running', [TimeSpan]::FromSeconds(30))
            if ($oldHealth) {
                Wait-PublicHealth $oldHealth.protocol_version $oldHealth.release_version
                Assert-PublicManifest $oldManifest $oldHealth.protocol_version
            }
            Write-Host "Restarted $ServiceName after rollback."
        } catch { $rollbackErrors.Add("Could not restart $ServiceName after rollback: $_") }
    }
    if ($rollbackErrors.Count) { throw "Release failed: $deploymentError`n$($rollbackErrors -join "`n")" }
    throw
} finally {
    foreach ($file in $files) {
        if ($file.Pending) {
            try { [IO.File]::Delete($file.Pending) } catch { Write-Warning "Could not clean '$($file.Pending)': $_" }
        }
    }
}

if ($env:GITHUB_OUTPUT) {
    "windows_url=$($manifest.windows.url)", "android_url=$($manifest.android.url)" |
        Add-Content -LiteralPath $env:GITHUB_OUTPUT -Encoding utf8
}
Write-Host "Published $Version and restarted $ServiceName."
