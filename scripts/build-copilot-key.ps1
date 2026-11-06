[CmdletBinding(DefaultParameterSetName = 'Existing')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Existing')]
    [ValidatePattern('^[a-fA-F0-9]{40}$')][string]$CertificateThumbprint,
    [Parameter(Mandatory, ParameterSetName = 'Development')][switch]$DevelopmentCertificate,
    [string]$TimestampUrl = 'http://timestamp.digicert.com',
    [string]$SdkBin
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$source = Join-Path $repo 'src-tauri/copilot-key'
$output = Join-Path $source 'generated'
if ($TimestampUrl -notmatch '^https?://[^\s]+$') { throw 'An HTTP(S) RFC3161 timestamp server is required' }
if (-not $SdkBin) {
    $sdk = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/bin'
    $SdkBin = Get-ChildItem -LiteralPath $sdk -Directory |
        Where-Object { $_.Name -match '^10\.0\.\d+\.0$' } |
        Sort-Object { [version]$_.Name } -Descending |
        ForEach-Object { Join-Path $_.FullName 'x64' } |
        Where-Object { Test-Path -LiteralPath (Join-Path $_ 'makeappx.exe') } |
        Select-Object -First 1
}
$makeappx = Join-Path $SdkBin 'makeappx.exe'
$signtool = Join-Path $SdkBin 'signtool.exe'
if (-not (Test-Path -LiteralPath $makeappx) -or -not (Test-Path -LiteralPath $signtool)) { throw 'Windows SDK MakeAppx and SignTool are required' }

[xml]$manifest = Get-Content -LiteralPath (Join-Path $source 'AppxManifest.xml') -Raw
$version = (Get-Content -LiteralPath (Join-Path $repo 'package.json') -Raw | ConvertFrom-Json).version
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'Package version must have three numeric components' }
$manifest.Package.Identity.Version = "$version.0"
$publisher = [string]$manifest.Package.Identity.Publisher
$store = [System.Security.Cryptography.X509Certificates.X509Store]::new('My', 'CurrentUser')
$store.Open('ReadWrite')
try {
    if ($DevelopmentCertificate) {
        $cert = $store.Certificates | Where-Object {
            $_.Subject -eq $publisher -and $_.FriendlyName -eq 'Helios AI development signing' -and
            $_.HasPrivateKey -and $_.NotAfter -gt (Get-Date).AddDays(30)
        } | Sort-Object NotAfter -Descending | Select-Object -First 1
        if (-not $cert) {
            # Persist a non-exportable user key; never write a private key into the repository.
            $parameters = [System.Security.Cryptography.CngKeyCreationParameters]::new()
            $parameters.Provider = [System.Security.Cryptography.CngProvider]::MicrosoftSoftwareKeyStorageProvider
            $parameters.KeyUsage = [System.Security.Cryptography.CngKeyUsages]::Signing
            $parameters.ExportPolicy = [System.Security.Cryptography.CngExportPolicies]::None
            $parameters.Parameters.Add([System.Security.Cryptography.CngProperty]::new('Length', [BitConverter]::GetBytes(3072), 'None'))
            $key = [System.Security.Cryptography.CngKey]::Create('RSA', "HeliosAI.Signing.$([guid]::NewGuid())", $parameters)
            $rsa = [System.Security.Cryptography.RSACng]::new($key)
            $request = [System.Security.Cryptography.X509Certificates.CertificateRequest]::new(
                $publisher, $rsa, [System.Security.Cryptography.HashAlgorithmName]::SHA256,
                [System.Security.Cryptography.RSASignaturePadding]::Pkcs1)
            $request.CertificateExtensions.Add([System.Security.Cryptography.X509Certificates.X509BasicConstraintsExtension]::new($false, $false, 0, $true))
            $request.CertificateExtensions.Add([System.Security.Cryptography.X509Certificates.X509KeyUsageExtension]::new('DigitalSignature', $true))
            $eku = [System.Security.Cryptography.OidCollection]::new()
            [void]$eku.Add([System.Security.Cryptography.Oid]::new('1.3.6.1.5.5.7.3.3'))
            $request.CertificateExtensions.Add([System.Security.Cryptography.X509Certificates.X509EnhancedKeyUsageExtension]::new($eku, $true))
            $cert = $request.CreateSelfSigned([DateTimeOffset]::UtcNow.AddMinutes(-5), [DateTimeOffset]::UtcNow.AddYears(2))
            $cert.FriendlyName = 'Helios AI development signing'
            $store.Add($cert)
        }
        $CertificateThumbprint = $cert.Thumbprint
    } else {
        $cert = $store.Certificates | Where-Object Thumbprint -eq $CertificateThumbprint | Select-Object -First 1
    }
    $usage = $cert.Extensions | Where-Object { $_.Oid.Value -eq '2.5.29.37' }
    if (-not $cert -or -not $cert.HasPrivateKey -or $cert.Subject -ne $publisher -or
        $cert.NotAfter -le (Get-Date) -or $cert.NotBefore -gt (Get-Date) -or
        '1.3.6.1.5.5.7.3.3' -notin $usage.EnhancedKeyUsages.Value) {
        throw "A valid code-signing certificate with private key and subject '$publisher' is required"
    }
    $work = Join-Path $repo "src-tauri/target/copilot-key/$([guid]::NewGuid())"
    $stage = Join-Path $work 'manifest'
    New-Item -ItemType Directory -Path $stage -Force | Out-Null
    $manifest.Save((Join-Path $stage 'AppxManifest.xml'))
    $package = Join-Path $work 'HeliosAI.identity.msix'
    & $makeappx pack /o /d $stage /nv /p $package
    if ($LASTEXITCODE -ne 0) { throw 'Identity package creation failed' }
    & $signtool sign /sha1 $CertificateThumbprint /s My /fd SHA256 /tr $TimestampUrl /td SHA256 $package
    if ($LASTEXITCODE -ne 0) { throw 'Identity package signing failed' }
    if (-not $DevelopmentCertificate) {
        & $signtool verify /pa /all /v $package
        if ($LASTEXITCODE -ne 0) { throw 'Identity package must have a trusted signature' }
    }
    # Publish resources only after packing and signing succeed.
    New-Item -ItemType Directory -Path $output, (Join-Path $output 'Assets'), (Join-Path $output 'Public') -Force | Out-Null
    Copy-Item -LiteralPath $package -Destination $output -Force
    Copy-Item -LiteralPath (Join-Path $source 'register.ps1') -Destination $output -Force
    # Unplated mark (no tile), generated by `pnpm icons`: Windows draws its own plate behind these.
    foreach ($logo in 'StoreLogo.png', 'Square150x150Logo.png', 'Square44x44Logo.png') {
        $asset = Join-Path $source "assets/$logo"
        if (-not (Test-Path -LiteralPath $asset)) { throw "Missing $asset; run 'pnpm icons' first" }
        Copy-Item -LiteralPath $asset -Destination (Join-Path $output 'Assets') -Force
    }
    Set-Content -LiteralPath (Join-Path $output 'Public/provider.txt') -Value 'Helios AI Copilot key provider' -Encoding utf8
    $evidence = Join-Path $repo 'src-tauri/target/copilot-key-signing'
    New-Item -ItemType Directory -Path $evidence -Force | Out-Null
    [IO.File]::WriteAllBytes((Join-Path $evidence 'Kevin-Bridgelal.cer'), $cert.Export('Cert'))
    @{ thumbprint = $CertificateThumbprint; subject = $publisher; development = [bool]$DevelopmentCertificate; package = $package } |
        ConvertTo-Json | Set-Content -LiteralPath (Join-Path $evidence 'signing.json') -Encoding utf8
    Write-Output "Signed Copilot key identity: $output (certificate $CertificateThumbprint)"
    if ($DevelopmentCertificate) { Write-Warning 'Development certificate only. Certificate trust has NOT been changed.' }
} finally { $store.Close() }
