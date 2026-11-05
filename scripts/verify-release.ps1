param([Parameter(Mandatory)][string]$TargetDir, [Parameter(Mandatory)][string]$PublicKeyFile, [Parameter(Mandatory)][string]$OutputDir)
$ErrorActionPreference = 'Stop'
$version = (Get-Content package.json -Raw | ConvertFrom-Json).version
if (Test-Path -LiteralPath $OutputDir) { throw 'Output directory must be new' }
$exe = Join-Path $TargetDir 'release/helios-ai.exe'
$identity = Join-Path $PSScriptRoot '../src-tauri/copilot-key/generated/HeliosAI.identity.msix'
$installers = @((Get-ChildItem -LiteralPath (Join-Path $TargetDir 'release/bundle/msi') -Filter '*.msi'), (Get-ChildItem -LiteralPath (Join-Path $TargetDir 'release/bundle/nsis') -Filter '*.exe')) | ForEach-Object { $_ }
if ($installers.Count -ne 2) { throw 'Expected exactly one MSI and one NSIS installer' }
foreach ($file in @($exe, $identity) + @($installers.FullName)) {
    $signature = Get-AuthenticodeSignature -LiteralPath $file
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Thumbprint -ne $env:WINDOWS_CERTIFICATE_THUMBPRINT -or -not $signature.TimeStamperCertificate) {
        throw "Valid timestamped Authenticode signature with configured identity required: $file"
    }
}
& pwsh -NoProfile -File scripts/verify-release-binary.ps1 -Binary $exe
if ($LASTEXITCODE -ne 0) { throw 'Development tooling verification failed' }
foreach ($file in $installers) {
    $sig = $file.FullName + '.sig'
    if (-not (Test-Path -LiteralPath $sig)) { throw "Missing updater signature: $sig" }
    Push-Location src-tauri
    try {
        & cargo run --locked --quiet --features updater --example verify-update -- $PublicKeyFile $file.FullName $sig $version
        if ($LASTEXITCODE -ne 0) { throw 'Updater signature failed' }
    } finally { Pop-Location }
}
New-Item -ItemType Directory -Path $OutputDir | Out-Null
$commit = & git rev-parse HEAD
if ($LASTEXITCODE -ne 0) { throw 'Source commit unavailable' }
@{ sourceCommit = $commit.Trim(); version = $version; preparedUtc = [DateTime]::UtcNow.ToString('o'); authenticodeThumbprint = $env:WINDOWS_CERTIFICATE_THUMBPRINT; installedAcceptance = 'unverified: owner clean-account qualification required'; publicationApproved = $false } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $OutputDir 'build-evidence.json') -Encoding utf8NoBOM
foreach ($file in $installers) {
    # GitHub normalizes spaces; make the manifest and uploaded names agree in advance.
    $assetName = $file.Name.Replace(' ', '.')
    Copy-Item -LiteralPath $file.FullName -Destination (Join-Path $OutputDir $assetName)
    Copy-Item -LiteralPath ($file.FullName + '.sig') -Destination (Join-Path $OutputDir ($assetName + '.sig'))
}
Copy-Item -LiteralPath THIRD-PARTY-NOTICES.txt, docs/RELEASE_NOTES.md -Destination $OutputDir
$nsis = $installers | Where-Object Extension -eq '.exe'
$assetName = $nsis.Name.Replace(' ', '.')
$latest = @{ version = $version; notes = (Get-Content docs/RELEASE_NOTES.md -Raw); pub_date = [DateTime]::UtcNow.ToString('o'); platforms = @{ 'windows-x86_64' = @{ signature = (Get-Content ($nsis.FullName + '.sig') -Raw).Trim(); url = "https://github.com/KB01111/ai-companion/releases/download/v$version/$([Uri]::EscapeDataString($assetName))" } } }
$latest | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $OutputDir 'latest.json') -Encoding utf8NoBOM
Get-ChildItem -LiteralPath $OutputDir -File | Sort-Object Name | ForEach-Object { "$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLower())  $($_.Name)" } | Set-Content -LiteralPath (Join-Path $OutputDir 'SHA256SUMS.txt') -Encoding utf8NoBOM
