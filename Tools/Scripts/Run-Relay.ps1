[CmdletBinding(DefaultParameterSetName = 'Local')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Join')]
    [ValidateSet(1, 2, 3)]
    [int]$Seat,

    [Parameter(ParameterSetName = 'Local')]
    [ValidateSet(2, 3)]
    [int]$Players = 2,

    [Parameter(ParameterSetName = 'Join')]
    [string]$ServerAddress = '127.0.0.1',

    [ValidateRange(1, 65535)]
    [int]$Port = 27015,

    [string]$ResourceDir,

    [string]$ClientExe
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
$client = if ($ClientExe) {
    (Resolve-Path -LiteralPath $ClientExe).Path
} else {
    Join-Path $root 'build\windows\Release\pvz-portable.exe'
}
if (-not (Test-Path -LiteralPath $client -PathType Leaf)) {
    throw 'Run Tools/Build-Windows.bat first.'
}

$address = [Net.IPAddress]::None
if (-not [Net.IPAddress]::TryParse($ServerAddress, [ref]$address) -or
    $address.AddressFamily -ne [Net.Sockets.AddressFamily]::InterNetwork) {
    throw 'ServerAddress must be an IPv4 address.'
}
if (-not $ResourceDir) {
    $ResourceDir = Join-Path $root 'local\zh-CN'
    if (-not (Test-Path -LiteralPath (Join-Path $ResourceDir 'main.pak') -PathType Leaf)) {
        $ResourceDir = Join-Path $root 'local\en-US'
    }
}
$resources = (Resolve-Path -LiteralPath $ResourceDir).Path
if (-not (Test-Path -LiteralPath (Join-Path $resources 'main.pak') -PathType Leaf) -or
    -not (Test-Path -LiteralPath (Join-Path $resources 'properties') -PathType Container)) {
    throw "Expected main.pak and properties in $resources."
}
& (Join-Path $PSScriptRoot 'Update-ChineseAssets.ps1') -ResourceDir $resources

$localMatch = $PSCmdlet.ParameterSetName -eq 'Local'
$processes = @()
try {
    if ($localMatch) {
        $buildDir = Split-Path -Parent $client
        $serverExe = Join-Path $buildDir 'pvz-relay-prototype.exe'
        if (-not (Test-Path -LiteralPath $serverExe -PathType Leaf)) {
            throw "The matching LAN service is missing from $buildDir. Run Tools/Build-Windows.bat first."
        }
        $server = Start-Process -FilePath $serverExe -WorkingDirectory $buildDir -PassThru `
            -ArgumentList '--listen', "127.0.0.1:$Port", '--seats', $Players
        $processes += $server

        $listening = $false
        for ($attempt = 0; $attempt -lt 20; $attempt++) {
            if ($server.HasExited) { throw "The relay server could not start on port $Port." }
            $probe = New-Object Net.Sockets.TcpClient
            try {
                $probe.Connect([Net.IPAddress]::Loopback, $Port)
                $listening = -not $server.HasExited
            } catch [Net.Sockets.SocketException] {
                Start-Sleep -Milliseconds 100
            } finally {
                $probe.Dispose()
            }
            if ($listening) { break }
        }
        if (-not $listening) { throw "The relay server did not open port $Port." }
    }

    $seats = if ($localMatch) { 1..$Players } else { $Seat }
    foreach ($number in $seats) {
        $profile = Join-Path $root "local\relay-test\seat-$number"
        New-Item -ItemType Directory -Path $profile -Force | Out-Null
        $endpoint = '{0}:{1}:{2}' -f $address, $Port, $number
        $arguments = '-windowed', "-resdir=`"$resources`"", "-savedir=`"$profile`"", "-relay-test=$endpoint"
        $processes += Start-Process -FilePath $client -WorkingDirectory (Split-Path $client) `
            -ArgumentList $arguments -PassThru
        Write-Output "Launched seat $number for ${address}:$Port"
    }
} catch {
    foreach ($process in $processes) {
        if (-not $process.HasExited) { Stop-Process -Id $process.Id }
    }
    throw
}
