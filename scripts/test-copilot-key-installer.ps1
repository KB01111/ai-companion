param([Parameter(Mandatory)][string]$Msi)
$ErrorActionPreference = 'Stop'
$installer = New-Object -ComObject WindowsInstaller.Installer
$database = $installer.OpenDatabase((Resolve-Path -LiteralPath $Msi).ProviderPath, 0)
$view = $database.OpenView('SELECT `Action`, `Sequence` FROM `InstallExecuteSequence`')
$view.Execute()
$sequence = @{}
while ($record = $view.Fetch()) { $sequence[$record.StringData(1)] = $record.IntegerData(2) }
$view.Close()
foreach ($ordered in @(
    @('InstallInitialize', 'RollbackRestorePreviousCopilotIdentity', 'RemoveExistingProducts'),
    @('InstallFiles', 'RollbackRemoveCopilotIdentity', 'RegisterCopilotIdentity', 'InstallFinalize'),
    @('RollbackRestoreRemovedCopilotIdentity', 'RemoveCopilotIdentity', 'RemoveFiles')
)) {
    for ($i = 0; $i -lt $ordered.Count - 1; $i++) {
        $left = $ordered[$i]; $right = $ordered[$i + 1]
        if (-not $sequence.ContainsKey($left) -or -not $sequence.ContainsKey($right) -or $sequence[$left] -ge $sequence[$right]) {
            throw "Invalid MSI action order: $left ($($sequence[$left])) must precede $right ($($sequence[$right]))"
        }
    }
}
Write-Output 'MSI Copilot identity install, upgrade and rollback action order passed.'
