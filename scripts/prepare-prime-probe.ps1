param([string]$SourceRuntime = '')
$ErrorActionPreference = 'Stop'
function Get-Sha256([string]$Path) {
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $stream = [System.IO.File]::OpenRead($Path)
    try { return ([BitConverter]::ToString($sha.ComputeHash($stream))).Replace('-', '').ToLowerInvariant() }
    finally { $stream.Dispose(); $sha.Dispose() }
}
$repo = Split-Path $PSScriptRoot -Parent
$destination = Join-Path $repo 'src-tauri/target/prime-compatibility/runtime'
$lock = Get-Content (Join-Path $repo 'src-tauri/analysis-runtime.lock.json') -Raw | ConvertFrom-Json
New-Item -ItemType Directory -Force -Path $destination | Out-Null
if (-not $SourceRuntime) {
    # Build preparation only. The product never invokes this downloader.
    $archive = $lock.archives[0]
    $cache = Join-Path $repo 'src-tauri/target/prime-compatibility/downloads'
    New-Item -ItemType Directory -Force -Path $cache | Out-Null
    $download = Join-Path $cache $archive.name
    if (-not (Test-Path -LiteralPath $download)) {
        Invoke-WebRequest -UseBasicParsing -Uri $archive.url -OutFile $download
    }
    if ((Get-Item -LiteralPath $download).Length -ne $archive.size -or (Get-Sha256 $download) -ne $archive.sha256) {
        throw 'The pinned CPython archive hash or size differs.'
    }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $package = [IO.Compression.ZipFile]::OpenRead($download)
    try {
        foreach ($entry in $lock.files.PSObject.Properties) {
            if ($entry.Name.Contains('/') -or $entry.Name -eq 'bootstrap.py') { continue }
            $member = $package.GetEntry($entry.Name)
            if ($null -eq $member -or $member.Length -ne $entry.Value.size) { throw "Missing or changed CPython member: $($entry.Name)" }
            $output = Join-Path $destination $entry.Name
            [IO.Compression.ZipFileExtensions]::ExtractToFile($member, $output, $true)
            if ((Get-Sha256 $output) -ne $entry.Value.sha256) { throw "CPython member hash differs: $($entry.Name)" }
        }
    } finally { $package.Dispose() }
    $SourceRuntime = $destination
}
# Copy only the locked embeddable interpreter, never the installed analysis packages.
# The installed app is a read-only source, not the interpreter used by this probe.
$payload = [ordered]@{}
foreach ($entry in $lock.files.PSObject.Properties) {
    if ($entry.Name.Contains('/') -or $entry.Name -eq 'bootstrap.py') { continue }
    $source = Join-Path $SourceRuntime $entry.Name
    if ((Get-Sha256 $source) -ne $entry.Value.sha256) {
        throw "Source hash mismatch: $($entry.Name)"
    }
    if ([IO.Path]::GetFullPath($source) -ne [IO.Path]::GetFullPath((Join-Path $destination $entry.Name))) {
        Copy-Item -LiteralPath $source -Destination (Join-Path $destination $entry.Name) -Force
    }
    $payload[$entry.Name] = $entry.Value
}
$bootstrap = Join-Path $repo 'tools/prime-compatibility/bootstrap.py'
Copy-Item -LiteralPath $bootstrap -Destination (Join-Path $destination 'probe.py') -Force
$payload['probe.py'] = @{ sha256 = (Get-Sha256 $bootstrap); size = (Get-Item -LiteralPath $bootstrap).Length }
@{ pythonVersion = $lock.pythonVersion; archive = $lock.archives[0]; files = $payload } | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $destination 'manifest.json') -Encoding UTF8
Write-Output "Prepared verified dedicated probe runtime: $destination"
