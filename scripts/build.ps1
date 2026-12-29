# Build the portable Windows x64 package with the same target as GitHub Actions.
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    $target = 'x86_64-pc-windows-msvc'
    $build = Join-Path $PWD 'target'
    cargo build --locked --release --target $target --target-dir $build
    if ($LASTEXITCODE) { throw 'Spicy build failed' }
    $dist = New-Item -ItemType Directory -Path 'dist' -Force
    $exe = Join-Path $dist.FullName 'Spicy.exe'
    Copy-Item -LiteralPath (Join-Path $build "$target\release\spicy.exe") -Destination $exe
    $hash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  Spicy.exe" | Set-Content -LiteralPath "$exe.sha256" -Encoding ascii
    Get-Item -LiteralPath $exe
} finally {
    Pop-Location
}
