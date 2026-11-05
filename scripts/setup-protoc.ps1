# LanceDB's Lance format crates compile protobuf schemas. Fetch a pinned, checksummed
# protoc distribution through Cargo rather than relying on the runner image's PATH.
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Install protobuf-compiler on this platform and set PROTOC.' }
if ($env:PROTOC -and (Test-Path -LiteralPath $env:PROTOC)) {
    & $env:PROTOC --version
    if ($LASTEXITCODE -ne 0) { throw 'PROTOC is not executable.' }
    return
}
cargo info protoc-bin-vendored-win32@3.3.0 | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'Could not fetch the pinned protobuf compiler.' }
$vectorCargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$vectorProtoc = Get-ChildItem -LiteralPath (Join-Path $vectorCargoHome 'registry/src') -Directory |
    ForEach-Object { Join-Path $_.FullName 'protoc-bin-vendored-win32-3.3.0/bin/protoc.exe' } |
    Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
if (-not $vectorProtoc) { throw 'The fetched protobuf compiler could not be located.' }
$env:PROTOC = $vectorProtoc
if ($env:GITHUB_ENV) { "PROTOC=$vectorProtoc" | Out-File -FilePath $env:GITHUB_ENV -Append -Encoding utf8 }
& $env:PROTOC --version
if ($LASTEXITCODE -ne 0) { throw 'The fetched protobuf compiler is not executable.' }
