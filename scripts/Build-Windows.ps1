[CmdletBinding()]
param(
    [ValidateSet('Debug', 'Release')]
    [string]$Configuration = 'Release',
    [string]$OutputDirectory
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$source = Join-Path $root 'client'
$build = Join-Path $root 'build\windows'
$outputDir = if ($OutputDirectory) { [IO.Path]::GetFullPath($OutputDirectory) } else { Join-Path $build $Configuration }
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (-not (Test-Path -LiteralPath $vswhere -PathType Leaf)) {
    throw 'Visual Studio Installer with vswhere is required.'
}

$vs = & $vswhere -latest -version '[18.0,19.0)' -products '*' `
    -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 Microsoft.VisualStudio.Component.VC.CMake.Project `
    -property installationPath
if (-not $vs) {
    throw 'Install the Desktop development with C++ workload in Visual Studio 2026.'
}

$cmake = Join-Path $vs 'Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe'
$vcpkg = if ($env:VCPKG_ROOT) { $env:VCPKG_ROOT } else { Join-Path $vs 'VC\vcpkg' }
$toolchain = Join-Path $vcpkg 'scripts\buildsystems\vcpkg.cmake'
if (-not (Test-Path -LiteralPath $toolchain -PathType Leaf)) {
    throw 'Install the Visual Studio vcpkg component or set VCPKG_ROOT.'
}
if (-not (Test-Path -LiteralPath (Join-Path $source 'CMakeLists.txt') -PathType Leaf)) {
    throw "PvZ-Portable source is missing from $source"
}

& $cmake -S $source -B $build -G 'Visual Studio 18 2026' -A x64 `
    "-DCMAKE_TOOLCHAIN_FILE=$toolchain" '-DVCPKG_TARGET_TRIPLET=x64-windows-static' '-DCONSOLE=OFF'
if ($LASTEXITCODE -ne 0) {
    throw "CMake configure failed with exit code $LASTEXITCODE"
}

$buildOptions = @()
if ($OutputDirectory) {
    $buildOptions = @('--', "/p:OutDir=$outputDir\")
}
& $cmake --build $build --config $Configuration --parallel @buildOptions
if ($LASTEXITCODE -ne 0) {
    throw "CMake build failed with exit code $LASTEXITCODE"
}

$cargo = (Get-Command cargo -ErrorAction Stop).Source
$relayTarget = Join-Path $root 'server\target'
& $cargo build --offline --locked --release --manifest-path (Join-Path $root 'server\Cargo.toml') --target-dir $relayTarget
if ($LASTEXITCODE -ne 0) {
    throw "Rust relay build failed with exit code $LASTEXITCODE"
}
Copy-Item -LiteralPath (Join-Path $relayTarget 'release\pvz-relay-prototype.exe') -Destination $outputDir -Force

Write-Output (Join-Path $outputDir 'pvz-portable.exe')
