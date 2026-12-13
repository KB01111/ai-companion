# LanceDB's Lance format crates compile protobuf schemas. Fetch a pinned, checksummed
# protoc distribution through Cargo rather than relying on the runner image's PATH.
# The win32 and linux-x86_64 vendored crates are the same upstream workspace release.
$ErrorActionPreference = 'Stop'
# The PROTOC early-return must come before the platform selection: the old Windows
# guard threw on any non-Windows runner (the Linux self-hosted runner in round-4
# run 49052135793) before a preinstalled PROTOC could be honoured.
if ($env:PROTOC -and (Test-Path -LiteralPath $env:PROTOC)) {
    & $env:PROTOC --version
    if ($LASTEXITCODE -ne 0) { throw 'PROTOC is not executable.' }
    return
}
$onWindows = [System.Environment]::OSVersion.Platform -eq [System.PlatformID]::Win32NT
if ($onWindows) {
    $crate = 'protoc-bin-vendored-win32@3.3.0'
    $relativeProtoc = 'protoc-bin-vendored-win32-3.3.0/bin/protoc.exe'
} elseif ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq [System.Runtime.InteropServices.Architecture]::X64) {
    $crate = 'protoc-bin-vendored-linux-x86_64@3.3.0'
    $relativeProtoc = 'protoc-bin-vendored-linux-x86_64-3.3.0/bin/protoc'
} else {
    throw 'Install protobuf-compiler on this platform and set PROTOC.'
}
cargo info $crate | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'Could not fetch the pinned protobuf compiler.' }
# $env:USERPROFILE can be unset for the runner service account (round-1 run
# 49048681168) and is always unset on Linux, so resolve via CARGO_HOME, then
# USERPROFILE, then GetFolderPath('UserProfile'), then $HOME.
$vectorCargoHome = $env:CARGO_HOME
if (-not $vectorCargoHome) {
    $userProfile = $env:USERPROFILE
    if (-not $userProfile) { $userProfile = [Environment]::GetFolderPath('UserProfile') }
    if (-not $userProfile) { $userProfile = $HOME }
    if (-not $userProfile) { throw 'Cannot resolve user profile for .cargo' }
    $vectorCargoHome = Join-Path $userProfile '.cargo'
}
$vectorProtoc = Get-ChildItem -LiteralPath (Join-Path $vectorCargoHome 'registry/src') -Directory |
    ForEach-Object { Join-Path $_.FullName $relativeProtoc } |
    Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
if (-not $vectorProtoc) { throw 'The fetched protobuf compiler could not be located.' }
if (-not $onWindows -and (Get-Command chmod -ErrorAction SilentlyContinue)) { & chmod +x $vectorProtoc }
$env:PROTOC = $vectorProtoc
if ($env:GITHUB_ENV) { "PROTOC=$vectorProtoc" | Out-File -FilePath $env:GITHUB_ENV -Append -Encoding utf8 }
& $env:PROTOC --version
if ($LASTEXITCODE -ne 0) { throw 'The fetched protobuf compiler is not executable.' }
