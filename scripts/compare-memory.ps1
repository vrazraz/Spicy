# Compare the two instrumented release builds in fresh processes.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ScanPath,
    [Parameter(Mandatory)][string]$Report,
    [ValidateSet('refresh','walk','image')][string]$Mode = 'refresh',
    [ValidateRange(1,100)][int]$Pairs = 4,
    [ValidateRange(1,100)][int]$Scans = 7
)
$ErrorActionPreference = 'Stop'
if (Test-Path -LiteralPath $Report) { throw 'Choose a new report filename.' }
$target = Join-Path $PSScriptRoot '..\target'
$binaries = @{
    before = Join-Path $target 'spaci-memory-before.exe'
    after = Join-Path $target 'spaci-bench.exe'
}
foreach ($path in $binaries.Values) {
    if (!(Test-Path -LiteralPath $path -PathType Leaf)) { throw "Missing build: $path" }
}
# Hold only the summary in RAM until the final scan. Writing during a run
# would change that drive's USN journal and invalidate comparisons.
$results = foreach ($pair in 1..$Pairs) {
    $order = if ($pair % 2) { 'before','after' } else { 'after','before' }
    foreach ($build in $order) {
        $exe = $binaries[$build]
        $csv = & $exe --bench $Mode $ScanPath $Scans
        if ($LASTEXITCODE -ne 0) { throw "$build failed in pair $pair" }
        $rows = @($csv | ConvertFrom-Csv)
        if ($rows.Count -ne $Scans -or !$rows[0].peak_working_set_bytes) {
            throw "Expected $Scans rows with Windows memory counters from $build"
        }
        $rows | Select-Object @{Name='pair';Expression={$pair}}, @{Name='build';Expression={$build}}, *
    }
}
$results | Export-Csv -NoClobber -NoTypeInformation -Encoding ascii -LiteralPath $Report
