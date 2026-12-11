# Windows PowerShell 5.1+. Invoke as a forced noninteractive OpenSSH command.
$ErrorActionPreference = 'Stop'
$serviceName = 'PvZRelayServer'
$versionPattern = '\A[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?\z'
$digestPattern = '\A[0-9a-f]{64}\z'
$utf8 = [Text.UTF8Encoding]::new($false, $true)
$noBackup = [Management.Automation.Language.NullString]::Value

function Read-Payload([IO.Stream]$InputStream, [string]$Path, [long]$Length, [string]$Hash) {
    $file = [IO.File]::Open($Path, 'CreateNew', 'Write', 'None')
    try {
        $buffer = [byte[]]::new(65536)
        while ($Length -gt 0) {
            $count = $InputStream.Read($buffer, 0, [int][Math]::Min($buffer.Length, $Length))
            if ($count -eq 0) { throw 'The release upload was truncated.' }
            $file.Write($buffer, 0, $count)
            $Length -= $count
        }
    } finally {
        $file.Dispose()
    }
    if ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -ine $Hash) {
        throw 'Release upload SHA-256 mismatch.'
    }
}

function Compare-ReleaseVersion([string]$Left, [string]$Right) {
    if ($Left -cnotmatch $versionPattern -or $Right -cnotmatch $versionPattern) { throw 'Invalid release version.' }
    $a = $Left -split '-', 2
    $b = $Right -split '-', 2
    $order = ([version]$a[0]).CompareTo([version]$b[0])
    if ($order -or $a.Count -eq 1 -or $b.Count -eq 1) {
        if ($order) { return $order }
        return $b.Count - $a.Count
    }
    $a = $a[1].Split('.')
    $b = $b[1].Split('.')
    for ($i = 0; $i -lt [Math]::Min($a.Count, $b.Count); $i++) {
        $leftNumber = $a[$i] -match '\A[0-9]+\z'
        $rightNumber = $b[$i] -match '\A[0-9]+\z'
        if ($leftNumber -and $rightNumber) {
            $leftDigits = $a[$i].TrimStart('0')
            $rightDigits = $b[$i].TrimStart('0')
            $order = $leftDigits.Length.CompareTo($rightDigits.Length)
            if (!$order) { $order = [string]::CompareOrdinal($leftDigits, $rightDigits) }
        } elseif ($leftNumber -ne $rightNumber) {
            $order = [int]$rightNumber - [int]$leftNumber
        } else {
            $order = [string]::CompareOrdinal($a[$i], $b[$i])
        }
        if ($order) { return $order }
    }
    return $a.Count - $b.Count
}

function Wait-RelayHealth([string]$Version, [uint32]$Protocol) {
    $deadline = [DateTime]::UtcNow.AddSeconds(30)
    do {
        try {
            $health = Invoke-RestMethod "$localUrl/health" -UseBasicParsing -TimeoutSec 3
            if ($health.status -eq 'ok' -and [string]$health.release_version -ceq $Version -and
                $health.protocol_version -eq $Protocol) { return }
        } catch {
            # A newly started service may not be listening yet.
        }
        Start-Sleep -Milliseconds 500
    } while ([DateTime]::UtcNow -lt $deadline)
    throw 'The relay did not report the expected release version and protocol.'
}

function Stop-Relay {
    Stop-Service -Name $serviceName
    (Get-Service -Name $serviceName).WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
}

function Assert-ServedManifest($Expected) {
    $served = Invoke-RestMethod "$localUrl/version.json" -UseBasicParsing -TimeoutSec 5
    if ($served.latest_version -cne $Expected.latest_version -or $served.min_protocol -ne $Expected.min_protocol -or
        $served.changelog -cne $Expected.changelog -or $served.windows.url -cne $Expected.windows.url -or
        $served.windows.sha256 -cne $Expected.windows.sha256 -or $served.android.url -cne $Expected.android.url -or
        $served.android.sha256 -cne $Expected.android.sha256) {
        throw 'The relay is not serving the installed release manifest.'
    }
}

if ($env:SSH_ORIGINAL_COMMAND -cne 'pvz-release-v1') { throw 'Expected the PVZ release upload command.' }
$config = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'deploy.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$exe = $config.server_exe
$manifest = $config.version_file
if ($exe -notmatch '\A[A-Za-z]:[/\\]' -or $manifest -notmatch '\A[A-Za-z]:[/\\]' -or
    ![IO.File]::Exists($exe) -or $config.port -notmatch '\A[1-9][0-9]{0,4}\z' -or $config.port -gt 65535) {
    throw 'Invalid local deployment configuration.'
}
$localUrl = "http://127.0.0.1:$($config.port)"
$lock = [IO.File]::Open("$manifest.deploy.lock", 'OpenOrCreate', 'ReadWrite', 'None')
$id = [Guid]::NewGuid().ToString('N')
$stamp = (Get-Date -Format 'yyyyMMdd_HHmmss_fff') + '_' + $id
$exePending = "$exe.$id.tmp"
$manifestPending = "$manifest.$id.tmp"
$exeBackup = "$exe.bak_$stamp"
$manifestBackup = "$manifest.bak_$stamp"
$hadManifest = [IO.File]::Exists($manifest)
$serviceTouched = $false
$exeInstalled = $false
$manifestInstalled = $false
try {
    $inputStream = [Console]::OpenStandardInput()
    $header = [Text.StringBuilder]::new()
    while (($byte = $inputStream.ReadByte()) -ne 10) {
        if ($byte -lt 32 -or $byte -gt 126 -or $header.Length -ge 1024) { throw 'Invalid release upload header.' }
        $null = $header.Append([char]$byte)
    }
    $upload = $header.ToString() | ConvertFrom-Json
    if ($upload.exe_bytes -notmatch '\A[1-9][0-9]{0,7}\z' -or $upload.exe_bytes -gt 33554432 -or
        $upload.manifest_bytes -notmatch '\A[1-9][0-9]{0,4}\z' -or $upload.manifest_bytes -gt 65536 -or
        $upload.exe_sha -cnotmatch $digestPattern -or $upload.manifest_sha -cnotmatch $digestPattern) {
        throw 'Invalid release upload lengths or hashes.'
    }
    Read-Payload $inputStream $manifestPending $upload.manifest_bytes $upload.manifest_sha
    $next = [IO.File]::ReadAllText($manifestPending, $utf8) | ConvertFrom-Json
    if ($next.latest_version -cnotmatch $versionPattern -or
        $next.min_protocol -notmatch '\A[1-9][0-9]{0,9}\z' -or $next.min_protocol -gt [uint32]::MaxValue -or
        $next.changelog -isnot [string]) { throw 'Invalid release manifest.' }
    $base = "https://cnb.cool/pvz-relay/pvz-releases/-/releases/download/v$($next.latest_version)"
    if ($next.windows.url -cne "$base/pvz-relay-windows-x64-full.zip" -or
        $next.android.url -cne "$base/pvz-relay-android-arm64-v8a-full.apk" -or
        $next.windows.sha256 -cnotmatch $digestPattern -or $next.android.sha256 -cnotmatch $digestPattern) {
        throw 'Invalid CNB client package entries.'
    }
    Read-Payload $inputStream $exePending $upload.exe_bytes $upload.exe_sha
    if ($inputStream.ReadByte() -ne -1) { throw 'Unexpected trailing release data.' }

    $oldHealth = Invoke-RestMethod "$localUrl/health" -UseBasicParsing -TimeoutSec 5
    if ($hadManifest) {
        $oldManifest = [IO.File]::ReadAllText($manifest, $utf8) | ConvertFrom-Json
        if ((Compare-ReleaseVersion $next.latest_version $oldManifest.latest_version) -lt 0) {
            throw 'The incoming release would downgrade the active manifest.'
        }
    }
    if ($oldHealth.release_version -and (Compare-ReleaseVersion $next.latest_version $oldHealth.release_version) -lt 0) {
        throw 'The incoming release would downgrade the running relay.'
    }
    $sameExe = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ieq $upload.exe_sha
    if (!$sameExe) {
        $serviceTouched = $true
        Stop-Relay
        [IO.File]::Replace($exePending, $exe, $exeBackup)
        $exeInstalled = $true
        Start-Service -Name $serviceName
    }
    Wait-RelayHealth $next.latest_version $next.min_protocol
    $sameManifest = $hadManifest -and (
        (Get-FileHash -LiteralPath $manifest -Algorithm SHA256).Hash -ieq $upload.manifest_sha)
    if (!$sameManifest) {
        if ($hadManifest) {
            [IO.File]::Replace($manifestPending, $manifest, $manifestBackup)
        } else {
            [IO.File]::Move($manifestPending, $manifest)
        }
        $manifestInstalled = $true
    }
    Assert-ServedManifest $next
    Write-Output "Active PVZ release $($next.latest_version)"
} catch {
    $deploymentError = $_
    $rollbackErrors = [Collections.Generic.List[string]]::new()
    if ($manifestInstalled) {
        try {
            if ($hadManifest) {
                [IO.File]::Replace($manifestBackup, $manifest, $noBackup)
            } else {
                [IO.File]::Delete($manifest)
            }
        } catch { $rollbackErrors.Add("Manifest restore failed: $_") }
    }
    if ($serviceTouched) {
        try {
            if ($exeInstalled) {
                Stop-Relay
                [IO.File]::Replace($exeBackup, $exe, $noBackup)
            }
            if ((Get-Service -Name $serviceName).Status -ne 'Running') {
                Start-Service -Name $serviceName
            }
            Wait-RelayHealth $oldHealth.release_version $oldHealth.protocol_version
        } catch { $rollbackErrors.Add("Service restore failed: $_") }
    }
    if ($rollbackErrors.Count) { throw "$deploymentError `n$($rollbackErrors -join `"`n`")" }
    throw
} finally {
    $lock.Dispose()
    foreach ($path in @($exePending, $manifestPending)) {
        try { [IO.File]::Delete($path) } catch { Write-Warning "Could not remove $path" }
    }
}
