# PowerShell 7. Build, train and measure Spicy without instrumenting build scripts.
[CmdletBinding()]
param(
    [string[]]$TrainingPaths = @((Join-Path $PSScriptRoot '..\src')),
    [string]$Image,
    [ValidateRange(1,1000)][int]$Runs = 5
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
function Invoke-SpicyCargo {
    & cargo @args
    if ($LASTEXITCODE -ne 0) { throw "Cargo failed ($LASTEXITCODE)" }
}
function Invoke-SpicySample {
    param([string]$Binary, $Item, [int]$Count)
    $csv = & $Binary --bench $Item.mode $Item.path $Count
    if ($LASTEXITCODE -ne 0) { throw "Scan failed for $($Item.path)" }
    $csv | ConvertFrom-Csv | Select-Object @{Name='sample';Expression={$Item.index}}, *
}
Push-Location -LiteralPath $root
try {
    $sysroot = rustc --print sysroot
    $hostTriple = ((rustc -vV | Select-String '^host: ').Line -split ' ')[1]
    $tool = Join-Path $sysroot "lib\rustlib\$hostTriple\bin\llvm-profdata.exe"
    if (-not (Test-Path -LiteralPath $tool)) { throw 'Run rustup component add llvm-tools-preview first.' }
    $target = (cargo metadata --format-version 1 --no-deps --locked | ConvertFrom-Json).target_directory
    $binary = Join-Path $target 'release\spicy.exe'
    $out = Join-Path $target ('pgo\' + [guid]::NewGuid().ToString('N'))
    $raw = Join-Path $out 'raw'
    $profile = Join-Path $out 'spicy.profdata'
    New-Item -Type Directory -Path $raw -Force | Out-Null
    $samples = @()
    foreach ($path in $TrainingPaths) {
        $dir = Get-Item -LiteralPath $path
        if (-not $dir.PSIsContainer) { throw "Expected directory: $path" }
        $samples += [pscustomobject]@{index=$samples.Count;mode='auto';path=$dir.FullName}
    }
    if ($Image) {
        $samples += [pscustomobject]@{index=$samples.Count;mode='image';path=(Get-Item -LiteralPath $Image).FullName}
    }
    if (!$samples.Count) { throw 'No training samples' }
    Write-Host "Results in $out"
    Invoke-SpicyCargo build --locked --release --features bench
    Copy-Item -LiteralPath $binary -Destination (Join-Path $out 'baseline.exe')
    Invoke-SpicyCargo rustc --locked --release --features bench '--' "-Cprofile-generate=$raw"
    foreach ($sample in $samples) {
        Invoke-SpicySample $binary $sample $Runs |
            Export-Csv -LiteralPath (Join-Path $out 'training.csv') -Append -Encoding utf8
    }
    & $tool merge -o $profile $raw
    if ($LASTEXITCODE -ne 0) { throw 'llvm-profdata failed' }
    Invoke-SpicyCargo rustc --locked --release --features bench '--' "-Cprofile-use=$profile"
    Copy-Item -LiteralPath $binary -Destination (Join-Path $out 'optimized.exe')
    # Alternate first place and run one scan per process for both builds.
    foreach ($sample in $samples) {
        for ($i=1; $i -le $Runs; $i++) {
            $stages = if ($i % 2) { 'baseline','optimized' } else { 'optimized','baseline' }
            foreach ($stage in $stages) {
                $row = Invoke-SpicySample (Join-Path $out "$stage.exe") $sample 1
                $row.run = $i
                $row | Export-Csv -LiteralPath (Join-Path $out "$stage.csv") -Append -Encoding utf8
            }
        }
    }
    Invoke-SpicyCargo rustc --locked --release '--' "-Cprofile-use=$profile"
    Copy-Item -LiteralPath $binary -Destination (Join-Path $out 'spicy.exe')
    Write-Host "PGO desktop build in $out\spicy.exe"
} finally {
    Pop-Location
}
