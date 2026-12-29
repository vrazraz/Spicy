# Keep the ordinary target\release\spicy.exe and the 3D preview side by side.
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    $target = 'x86_64-pc-windows-msvc'
    $build = Join-Path $PWD 'target'
    cargo build --locked --release --target $target --target-dir $build
    if ($LASTEXITCODE) { throw 'Spicy 3D build failed' }
    $dist = New-Item -ItemType Directory -Path 'dist' -Force
    $exe = Join-Path $dist.FullName 'Spicy-3D.exe'
    Copy-Item -LiteralPath (Join-Path $build "$target\release\spicy.exe") -Destination $exe
    Get-Item -LiteralPath $exe
} finally {
    Pop-Location
}
