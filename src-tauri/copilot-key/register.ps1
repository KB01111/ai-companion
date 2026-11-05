[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('Register', 'Remove')][string]$Action,
    [Parameter(Mandatory)][string]$InstallDir,
    [ValidateSet('User', 'Machine')][string]$Scope = 'User'
)
$ErrorActionPreference = 'Stop'
$name = 'KevinBridgelal.HeliosAI'
try {
    if ($Action -eq 'Register') {
        $root = (Resolve-Path -LiteralPath $InstallDir).ProviderPath
        $package = Join-Path $root 'CopilotKey/HeliosAI.identity.msix'
        if (-not (Test-Path -LiteralPath $package -PathType Leaf)) {
            # Standard developer/unsigned installers do not ship optional identity resources.
            Write-Output 'Copilot key package is not included in this build.'
            exit 0
        }
        if (-not (Test-Path -LiteralPath (Join-Path $root 'helios-ai.exe') -PathType Leaf)) { throw 'Helios executable is missing' }
        if ($Scope -eq 'Machine') {
            Add-AppxPackage -Stage -Path $package -ExternalLocation $root -ErrorAction Stop
            Add-AppxProvisionedPackage -Online -PackagePath $package -SkipLicense -ErrorAction Stop | Out-Null
        } else {
            Add-AppxPackage -Path $package -ExternalLocation $root -ErrorAction Stop
        }
    } elseif ($Scope -eq 'Machine') {
        Get-AppxProvisionedPackage -Online -ErrorAction Stop | Where-Object DisplayName -eq $name | ForEach-Object {
            Remove-AppxProvisionedPackage -Online -PackageName $_.PackageName -ErrorAction Stop | Out-Null
        }
        Get-AppxPackage -AllUsers -Name $name -ErrorAction Stop | ForEach-Object {
            Remove-AppxPackage -Package $_.PackageFullName -AllUsers -ErrorAction Stop
        }
    } else {
        Get-AppxPackage -Name $name -ErrorAction Stop | ForEach-Object {
            Remove-AppxPackage -Package $_.PackageFullName -ErrorAction Stop
        }
    }
} catch {
    Write-Error "Copilot key $Action failed: $_" -ErrorAction Continue
    exit 1
}
