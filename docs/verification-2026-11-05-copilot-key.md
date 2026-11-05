# Copilot key, signing, updater and GPU verification — 2026-11-05

## Implemented

- Signed sparse identity package: `KevinBridgelal.HeliosAI`, publisher `CN=Kevin Bridgelal`, app `HeliosAI`, official Copilot-key provider extension and matching embedded executable identity.
- Optional identity resources and current-user NSIS/machine MSI registration and removal. MSI compensating actions restore prior installation identity during rollback using the previous MSI's machine-owned install location.
- Default-enabled in-app updater, real pinned public key, confirmed installation, visible install state and release-key consistency checks. Private updater material remains outside the repository with restricted file access.
- Submitted-frame wording for background FPS. The existing renderer still prefers a low-power WebGPU adapter.

## Passed

- All frontend tests: **384 tests / 60 files**.
- Release tooling tests: **12 tests**.
- Frontend type checking and production build.
- Full ESLint check with the unrelated `.claude` worktree excluded and explicit root directory. The unchanged default command encounters that nested worktree's ambiguous TypeScript root; no lint configuration was changed for this task.
- Formatting of changed supported files and `git diff --check`.
- Optimized native Windows build: `pnpm tauri build --config src-tauri/tauri.copilot-key.conf.json --no-bundle` (24m 47s).
- Windows SDK sparse-package packing/signing; CMS signature cryptographic verification, publisher and executable-identity contract.
- Both MSI and NSIS builds with timestamped Authenticode signatures under Kevin Bridgelal. Final standalone EXE signed after bundling.
- Final MSI contains the identity package, registration helper, public directory and all referenced logos.
- Final MSI ordering test: initialize → old-identity rollback scheduling → remove previous product; install files → new-identity rollback scheduling → register; uninstall compensation → unregister → remove files.
- Both generated updater signatures verify with the pinned public key using the existing offline verifier. A mismatched announced version and modified installer bytes are rejected.
- Registration helper syntax, optional-package absence and missing-executable failure behavior.

## Live GPU observation

Read-only Windows process/performance inspection identified the running installed
Helios app's WebView2 GPU process (PID 103008). It had no `disable-gpu` flag, and
Windows reported activity on its 3D engine (20% in one sample). Together with the
user's WebGPU/AMD RDNA-3 screenshot and the renderer's shader submission path,
this confirms active GPU use. This single sample is not an efficiency benchmark
or a measurement of GPU frame time.

## Signing and acceptance limits

The local certificate is self-signed, thumbprint
`270F48E7F2392FC4BE30955EF386D073D0544745`, with a non-exportable private key in
the current-user certificate store. SDK verification recognizes the signer and
DigiCert timestamp but rejects the untrusted root. No certificate trust was
changed. The exported `.cer` contains the public certificate only.

No installation replaced the running app. Physical Copilot-key selection/launch,
installed upgrade/uninstall/rollback failure injection, and a downloaded update
from a published future release remain unverified. No release was published and
no remote signing secrets were configured. Local installers retain source version
0.2.1; the currently installed build needs a manual installation to gain updater
support. A future update must announce a newer signed version.
