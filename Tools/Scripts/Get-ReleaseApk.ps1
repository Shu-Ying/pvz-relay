param(
    [Parameter(Mandatory)][string]$Android,
    [Parameter(Mandatory)][string]$ResourceDir
)
$ErrorActionPreference = 'Stop'
$apkDir = Join-Path $android 'app\build\outputs\apk\release'
$metadata = Get-Content -LiteralPath (Join-Path $apkDir 'output-metadata.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$expectedId = 'io.github.shuying.pvzrelay'
if ($metadata.applicationId -ne $expectedId -or @($metadata.elements).Count -ne 1) {
    throw "Expected one APK for $expectedId in $apkDir."
}
$apk = Join-Path $apkDir $metadata.elements[0].outputFile
if (-not (Test-Path -LiteralPath $apk -PathType Leaf)) {
    throw "Expected APK is missing: $apk"
}
$optionalPacks = @('ext_plants.pak', 'ext_zombies.pak', 'ext_maps.pak')
$existingPacks = @($optionalPacks | Where-Object { Test-Path -LiteralPath (Join-Path $ResourceDir $_) -PathType Leaf })
if ($existingPacks.Count -gt 0) {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive = [IO.Compression.ZipFile]::OpenRead($apk)
    try {
        foreach ($packName in $existingPacks) {
            $localPack = Join-Path $ResourceDir $packName
            $entry = $archive.GetEntry("assets/$packName")
            if (!$entry -or !$entry.Length -or $entry.Length -ne (Get-Item -LiteralPath $localPack).Length) {
                throw "Missing or incomplete assets/$packName in $apk"
            }
        }
    } finally { $archive.Dispose() }
}
Write-Output $apk
