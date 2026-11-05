# Copilot Key Implementation Plan

> Execute inline with the executing-plans skill, checking each deliverable.

**Goal:** Make signed Helios installations eligible for the Windows Copilot-key picker and clarify GPU metrics.

**Architecture:** A sparse identity package accompanies existing installers. Matching embedded identity enables Windows activation; existing single-instance handling focuses main. A PowerShell helper owns package registration and removal.

**Tech Stack:** Tauri 2, Windows SDK MakeAppx/SignTool, PowerShell, NSIS/WiX, React, Vitest.

## Global Constraints

- Publisher `CN=Kevin Bridgelal`; package `KevinBridgelal.HeliosAI`; application `HeliosAI`.
- Never override the user's Copilot-key selection or silently trust a certificate.
- Keep MSI/NSIS upgrade identity and application data paths unchanged.
- Submitted FPS is not GPU execution time or confirmed presentation rate.

### Task 1: Package and installer integration

Files: `src-tauri/copilot-key/AppxManifest.xml`, `src-tauri/app.manifest`,
`scripts/build-copilot-key.ps1`, `src-tauri/copilot-key/register.ps1`,
`src-tauri/tauri.copilot-key.conf.json`, installer templates, release scripts.

- [x] Add a failing Windows SDK contract check for missing/mismatched package identity and provider extension.
- [x] Declare the sparse app and matching executable identity.
- [x] Build/sign identity with the selected certificate, copying external assets and helper to generated resources.
- [x] Integrate register/remove into current-user NSIS and machine MSI, retaining identity during upgrades.
- [x] Require signed identity during signed release preparation and verify its signature.
- [x] Verify SDK packing, installer generation, and helper parsing/failure behavior.

### Task 2: Renderer wording

Files: `src/features/settings/GraphicsSettings.tsx`, `src/graphics/PerfOverlay.tsx`,
`src/graphics/protocol.ts`, `src/graphics/AuroraBackground.test.tsx`, architecture docs.

- [x] Change the existing expectation to `120.0 FPS (submitted)` and observe failure.
- [x] Explain that WebGPU draws the background while FPS counts submitted frames.
- [x] Correct metrics documentation and development overlay wording.
- [x] Run focused graphics tests, type checking and build.

### Task 3: Sign and verify local artifacts

- [x] Use an existing matching code-signing certificate or create a non-exportable development certificate.
- [x] Build current native binary and installers; sign with SHA256 and timestamp.
- [x] Inspect embedded identity and verify signatures cryptographically.
- [x] Review the complete diff and document local trust and installed-test limitations.

### Approved follow-up: in-app updates

- [x] Enable the existing updater in default builds and pin a real public verification key.
- [x] Keep the private signing key outside the repository with restricted access.
- [x] Show installation state and retain confirmation, unsaved-answer protection and retry behavior.
- [x] Require matching release keys and RFC3161 timestamps; verify signed artifacts and rejection of tampering/version mismatch.

See `docs/verification-2026-11-05-copilot-key.md` for evidence and installed-test limitations.
