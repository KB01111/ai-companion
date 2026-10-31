param([Parameter(Mandatory)][string]$Binary)
$ErrorActionPreference = 'Stop'
$text = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $Binary)))
$control = 'tauri-plugin-autostart-'
if (-not $text.Contains($control)) { throw 'Release tooling check control marker absent' }
foreach ($marker in 'tauri-plugin-mcp-bridge-', 'tauri-plugin-devtools-', 'devtools.crabnebula.dev') {
    if ($text.Contains($marker)) { throw "Release binary contains development tooling: $marker" }
}
