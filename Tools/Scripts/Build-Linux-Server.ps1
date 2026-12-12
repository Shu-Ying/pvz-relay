[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
$version = (Get-Content -LiteralPath (Join-Path $root 'VERSION') -Raw -Encoding UTF8).Trim()
$target = 'x86_64-unknown-linux-gnu'
$targetDir = Join-Path $root 'server\target'
$toolRoot = if ($env:PVZ_RELAY_LINUX_TOOLS) { $env:PVZ_RELAY_LINUX_TOOLS } else { Join-Path $root 'build\linux-tools' }

$previousPath = $env:Path
$previousFlags = $env:CFLAGS_x86_64_unknown_linux_gnu
$previousCcDefaults = $env:CRATE_CC_NO_DEFAULTS
$previousReleaseVersion = $env:PVZ_RELAY_RELEASE_VERSION
$previousZigCache = $env:ZIG_GLOBAL_CACHE_DIR
try {
    foreach ($directory in @((Join-Path $toolRoot 'bin'), (Join-Path $toolRoot 'python\ziglang'))) {
        if (Test-Path -LiteralPath $directory -PathType Container) {
            $env:Path = "$directory;$env:Path"
        }
    }
    $cargo = (Get-Command cargo.exe -CommandType Application | Select-Object -First 1).Source
    foreach ($tool in @('cargo-zigbuild.exe', 'zig.exe')) {
        if (-not (Get-Command $tool -CommandType Application -ErrorAction SilentlyContinue)) {
            throw "Missing $tool. Install cargo-zigbuild and Zig, or use the local tool layout in docs/building.md."
        }
    }

    # cc-rs otherwise injects its own unversioned target while compiling ring.
    $env:CRATE_CC_NO_DEFAULTS = '1'
    $env:CFLAGS_x86_64_unknown_linux_gnu = "-O3 -ffunction-sections -fdata-sections -fPIC $previousFlags".Trim()
    $env:PVZ_RELAY_RELEASE_VERSION = $version
    if (-not $env:ZIG_GLOBAL_CACHE_DIR -and (Test-Path -LiteralPath $toolRoot -PathType Container)) {
        $env:ZIG_GLOBAL_CACHE_DIR = Join-Path $toolRoot 'zig-cache'
    }
    & $cargo +stable zigbuild --locked --release --manifest-path (Join-Path $root 'server\Cargo.toml') `
        --target "$target.2.35" --target-dir $targetDir --features online-server --bin pvz-relay-server | Out-Host
    if ($LASTEXITCODE -ne 0) {
        throw "Linux Release build failed with exit code $LASTEXITCODE. Install the target with: rustup target add --toolchain stable $target"
    }
} finally {
    $env:Path = $previousPath
    $env:CFLAGS_x86_64_unknown_linux_gnu = $previousFlags
    $env:CRATE_CC_NO_DEFAULTS = $previousCcDefaults
    $env:PVZ_RELAY_RELEASE_VERSION = $previousReleaseVersion
    $env:ZIG_GLOBAL_CACHE_DIR = $previousZigCache
}

$binary = Join-Path $targetDir "$target\release\pvz-relay-server"
$reader = [IO.BinaryReader]::new([IO.File]::OpenRead($binary))
try {
    $header = $reader.ReadBytes(20)
    if ($header.Length -lt 20 -or [BitConverter]::ToString($header, 0, 6) -cne '7F-45-4C-46-02-01' -or
        $header[16] -notin @(2, 3) -or $header[17] -ne 0 -or $header[18] -ne 62 -or $header[19] -ne 0) {
        throw "Expected an x86-64 Linux ELF executable: $binary"
    }
} finally {
    $reader.Dispose()
}
Write-Output $binary
