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
$plantPack = Join-Path $ResourceDir 'ext_plants.pak'
if (Test-Path -LiteralPath $plantPack -PathType Leaf) {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive = [IO.Compression.ZipFile]::OpenRead($apk)
    try {
        $entry = $archive.GetEntry('assets/ext_plants.pak')
        if (!$entry -or !$entry.Length -or $entry.Length -ne (Get-Item -LiteralPath $plantPack).Length) {
            throw "Missing or incomplete assets/ext_plants.pak in $apk"
        }
    } finally { $archive.Dispose() }
}
Write-Output $apk
