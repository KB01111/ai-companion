$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
[xml]$package = Get-Content -LiteralPath (Join-Path $repo 'src-tauri/copilot-key/AppxManifest.xml') -Raw
[xml]$executable = Get-Content -LiteralPath (Join-Path $repo 'src-tauri/app.manifest') -Raw
$ns = [Xml.XmlNamespaceManager]::new($package.NameTable)
$ns.AddNamespace('p', $package.DocumentElement.NamespaceURI)
$ns.AddNamespace('uap3', 'http://schemas.microsoft.com/appx/manifest/uap/windows10/3')
$ns.AddNamespace('uap10', 'http://schemas.microsoft.com/appx/manifest/uap/windows10/10')
$identity = $package.SelectSingleNode('/p:Package/p:Identity', $ns)
$app = $package.SelectSingleNode('/p:Package/p:Applications/p:Application', $ns)
$embedded = $executable.SelectSingleNode('//*[local-name()="msix"]')
if ($identity.Name -ne 'KevinBridgelal.HeliosAI' -or $identity.Publisher -ne 'CN=Kevin Bridgelal') { throw 'Unexpected publisher or package identity' }
if ($embedded.packageName -ne $identity.Name -or $embedded.publisher -ne $identity.Publisher -or $embedded.applicationId -ne $app.Id) { throw 'Executable/package identities disagree' }
if ($app.Executable -ne 'helios-ai.exe' -or $app.GetAttribute('RuntimeBehavior', $ns.LookupNamespace('uap10')) -ne 'win32App') { throw 'Expected external Win32 executable activation' }
if ($package.SelectSingleNode('/p:Package/p:Properties/uap10:AllowExternalContent', $ns).InnerText -ne 'true') { throw 'External content must be enabled' }
$provider = $app.SelectSingleNode('p:Extensions/uap3:Extension/uap3:AppExtension', $ns)
if ($provider.Name -ne 'com.microsoft.windows.copilotkeyprovider') { throw 'Missing official Copilot key provider extension' }
foreach ($attribute in 'Id', 'DisplayName', 'Description', 'PublicFolder') {
    if (-not $provider.GetAttribute($attribute)) { throw "Missing provider attribute: $attribute" }
}
Write-Output 'Copilot manifest identity and activation contract passed.'
