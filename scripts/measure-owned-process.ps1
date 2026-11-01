param(
    [Parameter(Mandatory = $true)] [int] $RootProcessId,
    [ValidateRange(1, 60)] [int] $DurationSeconds = 60,
    [Parameter(Mandatory = $true)] [string] $OutputPath
)
$ErrorActionPreference = 'Stop'
if (Test-Path -LiteralPath $OutputPath) {
    throw 'Choose a new measurement output filename; existing files are never overwritten.'
}

# Passive measurement only. The caller verifies visibility and no active request through the UI.
# Never stop a process, read its command line, inspect credentials, or mutate application data.
function Read-OwnedTree {
    $rows = @(Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId)
    $ownedIds = [System.Collections.Generic.HashSet[int]]::new()
    [void] $ownedIds.Add($RootProcessId)
    do {
        $changed = $false
        foreach ($row in $rows) {
            if ($ownedIds.Contains([int] $row.ParentProcessId)) {
                if ($ownedIds.Add([int] $row.ProcessId)) { $changed = $true }
            }
        }
    } while ($changed)
    foreach ($processIdValue in $ownedIds) {
        $processValue = Get-Process -Id $processIdValue -ErrorAction SilentlyContinue
        if ($null -ne $processValue) {
            [pscustomobject] @{
                Identity = '{0}:{1}' -f $processValue.Id, $processValue.StartTime.ToUniversalTime().Ticks
                CpuSeconds = $processValue.TotalProcessorTime.TotalSeconds
                WorkingSetBytes = $processValue.WorkingSet64
                PrivateBytes = $processValue.PrivateMemorySize64
            }
        }
    }
}

$rootIdentity = (Get-Process -Id $RootProcessId).StartTime.ToUniversalTime().Ticks
$startedAt = [DateTime]::UtcNow.ToString('o')
$initial = @(Read-OwnedTree)
$initialIdentities = @($initial.Identity | Sort-Object)
$stable = $true
$peakWorking = 0L
$peakPrivate = 0L
$timer = [Diagnostics.Stopwatch]::StartNew()
do {
    Start-Sleep -Milliseconds 1000
    if ((Get-Process -Id $RootProcessId).StartTime.ToUniversalTime().Ticks -ne $rootIdentity) {
        throw 'The owned root process exited or its identifier was reused.'
    }
    $latest = @(Read-OwnedTree)
    if (@(Compare-Object $initialIdentities @($latest.Identity | Sort-Object)).Count -ne 0) { $stable = $false }
    $working = ($latest | Measure-Object WorkingSetBytes -Sum).Sum
    $private = ($latest | Measure-Object PrivateBytes -Sum).Sum
    $peakWorking = [Math]::Max($peakWorking, $working)
    $peakPrivate = [Math]::Max($peakPrivate, $private)
} while ($timer.Elapsed.TotalSeconds -lt $DurationSeconds)
$timer.Stop()
$cpuDelta = ($latest | Measure-Object CpuSeconds -Sum).Sum - ($initial | Measure-Object CpuSeconds -Sum).Sum
$elapsed = $timer.Elapsed.TotalSeconds
$logicalProcessors = [Environment]::ProcessorCount
$result = [ordered] @{
    rootProcessId = $RootProcessId
    startedAtUtc = $startedAt
    elapsedSeconds = $elapsed
    logicalProcessors = $logicalProcessors
    processCount = $latest.Count
    stableProcessSet = $stable
    validCpuComparison = $stable
    cpuSecondsDelta = $cpuDelta
    machineNormalizedCpuPercent = 100 * $cpuDelta / $elapsed / $logicalProcessors
    oneCoreCpuPercent = 100 * $cpuDelta / $elapsed
    treeWorkingSetBytes = $working
    treePrivateBytes = $private
    peakSampledWorkingSetBytes = $peakWorking
    peakSampledPrivateBytes = $peakPrivate
    note = 'Passive 1-second samples. Discard CPU comparison if the process set changed. Working sets may include shared pages. No baseline runtime comparison implied.'
}
$reportBytes = [Text.UTF8Encoding]::new($false).GetBytes(($result | ConvertTo-Json))
$reportStream = [IO.File]::Open($OutputPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
try {
    $reportStream.Write($reportBytes, 0, $reportBytes.Length)
} finally {
    $reportStream.Dispose()
}
$result | ConvertTo-Json -Compress
