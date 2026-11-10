param([Parameter(Mandatory = $true)][string]$RuntimeRoot)
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$packageRoot = (Resolve-Path -LiteralPath $RuntimeRoot).Path
if (-not [IO.Path]::IsPathRooted($packageRoot)) { throw 'An absolute prepared runtime directory is required' }
$config = Join-Path $repo 'src-tauri/target/prime-qualification.json'
$originalRoot = $env:HELIOS_PRIME_MXC_TEST_ROOT
Push-Location -LiteralPath $repo
try {
    # Validate against the same source-controlled manifest embedded by the test.
    # No hash or asset path from an installed receipt is trusted.
    & node scripts/prime-preview-config.mjs $config $packageRoot
    if ($LASTEXITCODE -ne 0) { throw 'Prime assets differ from the compiled candidate' }
    & (Join-Path $packageRoot 'python.exe') -I -B -c "import sys, unittest; sys.path.insert(0, 'tools/prime-compatibility'); result = unittest.TextTestRunner().run(unittest.defaultTestLoader.loadTestsFromNames(['test_prepare_runtime', 'test_assemble_distribution'])); sys.exit(not result.wasSuccessful())"
    if ($LASTEXITCODE -ne 0) { throw 'Prime build preparation regressions failed' }
    # Host unit tests replace every subprocess. Actual executable checks follow under MXC.
    & (Join-Path $packageRoot 'python.exe') -I -B tools/prime-compatibility/test_contained_commands.py
    if ($LASTEXITCODE -ne 0) { throw 'Prime contained command wrapper regressions failed' }
    & (Join-Path $packageRoot 'python.exe') -I -B tools/prime-compatibility/test_checkout_prepare.py
    if ($LASTEXITCODE -ne 0) { throw 'Prime checkout preparation regressions failed' }
    . (Join-Path $PSScriptRoot 'setup-protoc.ps1')
    $env:HELIOS_PRIME_MXC_TEST_ROOT = $packageRoot
    & cargo +1.95.0 test --manifest-path src-tauri/Cargo.toml --lib --features prime-runtime-mxc-tests agent::prime:: --locked -j 1 -- --include-ignored --nocapture
    if ($LASTEXITCODE -ne 0) { throw 'Prime native/actual-MXC qualification failed' }
    & cargo +1.95.0 test --manifest-path src-tauri/Cargo.toml --lib --features prime-runtime-mxc-tests agent::runtime::prime:: --locked -j 1 -- --include-ignored --nocapture
    if ($LASTEXITCODE -ne 0) { throw 'Prime native dispatcher/MXC qualification failed' }
    & cargo +1.95.0 test --manifest-path src-tauri/Cargo.toml --lib --features prime-runtime-mxc-tests agent::runtime::coding::tests:: --locked -j 1 -- --include-ignored --nocapture
    if ($LASTEXITCODE -ne 0) { throw 'Prime installed Coding dispatcher qualification failed' }
    & cargo +1.95.0 test --manifest-path src-tauri/Cargo.toml --lib --features prime-runtime-mxc-tests voice::tests::prime:: --locked -j 1 -- --include-ignored --nocapture
    if ($LASTEXITCODE -ne 0) { throw 'Prime voice and configured schedule qualification failed' }
} finally {
    $env:HELIOS_PRIME_MXC_TEST_ROOT = $originalRoot
    Pop-Location
}
