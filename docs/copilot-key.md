# Copilot key and signed updates

Helios AI can register in Windows' Copilot-key picker on Windows 11 build 22621
or later. It uses a sparse identity package alongside the existing installers.
The identity is `KevinBridgelal.HeliosAI`, application `HeliosAI`, publisher
`CN=Kevin Bridgelal`. Windows launch and the existing single-instance handler open
or focus the main window. Helios never changes the selected provider itself.

## Build the identity package

Run from the repository root in PowerShell 7 with the Windows SDK installed:

```powershell
./scripts/test-copilot-key.ps1
./scripts/build-copilot-key.ps1 -CertificateThumbprint $env:WINDOWS_CERTIFICATE_THUMBPRINT -TimestampUrl $env:WINDOWS_TIMESTAMP_URL
pnpm tauri build --config src-tauri/tauri.copilot-key.conf.json
```

The certificate must have a private key, code-signing usage, and a subject exactly
matching the manifest publisher. The executable and installers also need
Authenticode signing; the release-preparation workflow supplies their signing
configuration and verifies signatures before producing prepared artifacts.

For local development, `./scripts/build-copilot-key.ps1 -DevelopmentCertificate`
creates or reuses a non-exportable current-user key under Kevin Bridgelal's name.
It signs and timestamps the package and exports **only the public certificate**
to `src-tauri/target/copilot-key-signing/Kevin-Bridgelal.cer`. It does not change
certificate trust. A self-signed development build requires the certificate to be
trusted on the test computer before Windows can register its identity. It is not
a publicly trusted release. Never distribute or commit private signing keys.

The default RFC3161 timestamp URL uses HTTP because the installed Windows SDK
SignTool rejects HTTPS timestamp URLs. RFC3161 timestamp responses are signed;
installer/update downloads continue to require HTTPS. Release preparation accepts
HTTP(S) RFC3161 timestamp URLs; use an endpoint supported by the installed SDK.

## Install and choose the provider

Identity-enabled NSIS builds register for the current user. MSI builds stage and
provision identity machine-wide. Their uninstall paths remove the corresponding
identity; update uninstall paths preserve it for the replacement installation.
Standard builds without identity resources keep working as ordinary desktop apps.

After installing a trusted signed build, choose **Helios AI** under Windows
Settings → Personalization → Text input → Customize Copilot key on keyboard
(the location/label can vary by Windows version). Windows owns this choice.
Registration errors are surfaced by the installer instead of claiming success.
To retry, run `CopilotKey/register.ps1 -Action Register -InstallDir <installed-folder>`
from the installed app, with `-Scope Machine` from an elevated shell for MSI.

## In-app updates

Normal builds include the updater. With private Google updates configured, sign in
from **Settings → About**, then choose **Check for
updates**, then **Install update…** and confirm. The app checks for unsaved answers,
stops active work, verifies the downloaded installer signature against its pinned
updater public key, and restarts to install. Failed downloads can be retried.
Custom offline builds can use Cargo's `--no-default-features`.

The private update gateway and Google Desktop client are configured in
`src-tauri/update-service.json`. The gateway authorizes the approved Google account
and reads private GitHub releases with a server-held credential. See
[private Google updates](private-google-updates.md) for configuration and acceptance.
A release owner must publish compatible private `latest.json`, signed installer and
`.sig` assets before downloads are available. Preparing artifacts does not publish them.
An existing installation without updater support needs one manual installation
of an update-enabled build first.

The public verification key is committed in `src-tauri/tauri.conf.json`. The local
private key is in `%USERPROFILE%\.tauri\helios-ai-updater.key`, with access limited
to the current user and SYSTEM. Back it up securely: replacing it would strand
installed clients. Supply it to the protected release environment as
`TAURI_SIGNING_PRIVATE_KEY`, plus its password if configured. Release preparation
rejects a public-key override that differs from the app's pinned key.

## Renderer diagnostics

The aurora uses WebGPU, preferring the high-performance adapter and running in a worker
when supported. WebView2 normally hardware-accelerates the rest of the interface.
The FPS counter counts submitted frames, not GPU execution time or confirmed
displayed frames. A hidden window suspends the animation; Eco reduces its workload
without changing UI scrolling or typing. The screenshot's AMD RDNA-3 adapter
indicates the GPU background path, not CPU software rendering.

References: [Microsoft Copilot key providers](https://learn.microsoft.com/en-us/windows/apps/develop/windows-integration/microsoft-copilot-key-provider),
[sparse identity packaging](https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/grant-identity-to-nonpackaged-apps),
[WebView2 performance](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/performance),
[Tauri updater](https://v2.tauri.app/plugin/updater/).
