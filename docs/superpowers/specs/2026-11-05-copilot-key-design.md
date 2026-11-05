# Copilot key registration and renderer diagnostics

Approved by Kevin Bridgelal on 2026-11-05.

Keep the existing MSI and current-user NSIS installers. Add a signed sparse MSIX
identity package with publisher `CN=Kevin Bridgelal`, name
`KevinBridgelal.HeliosAI`, and application ID `HeliosAI`. Declare the official
`com.microsoft.windows.copilotkeyprovider` extension. Embed matching identity in
the executable manifest. Windows activation uses the existing ordinary-launch
and single-instance paths to open or focus the main window. Windows owns the
user's choice of provider; never write the BrandedKey selection registry keys.

Build the identity package with Windows SDK tools and include its visual assets,
public directory, and registration helper in installer resources. Register and
remove identity with the appropriate user or machine scope. Preserve registration
during installer upgrades. Existing unsigned builds remain usable without the
optional Copilot package. Signed release preparation requires the package.

Use Kevin's existing signing certificate if available. Otherwise create a
non-exportable development code-signing key in his current-user certificate
store, sign local artifacts, and export only the public certificate. Do not
silently change certificate trust. A self-signed artifact is local development
evidence, not proof of a publicly trusted release.

Rendering already uses a low-power WebGPU adapter and a worker where supported.
Rename the FPS measurement to submitted frames and explain that it does not
measure GPU execution or display presentation. Keep quality selection intact.

Verify manifest identity consistency, Windows SDK packing/signing, installer
generation, registration-helper error paths, frontend diagnostics, and native
launch behavior. Report any untested installed or physical-key behavior.

## Approved follow-up: in-app updates

Enable the existing Tauri updater in normal builds, retaining Settings → About
check/install confirmation and unsaved-answer protection. Commit only the public
verification key; keep private material outside the repository with restricted
access. Retain the established GitHub `latest.json` endpoint and require release
signatures that bind their version. Refuse accidental public-key changes during
release preparation. Publishing releases and adding remote signing secrets are
separate from local preparation.
