# Private Google Updates Implementation Plan

> Use subagent-driven-development with scoped ownership and a final security review.

**Goal:** Allow only kevinjbridgelal@gmail.com to sign into Helios using Google and download verified private updates through Cloudflare.

**Architecture:** Native desktop PKCE sign-in and credential vault; authenticated Worker with Google JWT verification and server-side private GitHub access; existing Tauri signature/version checks.

**Tech Stack:** Rust/Tauri, React, Cloudflare Workers, JOSE, Google OpenID Connect.

## Contracts

- Worker routes: `GET /session` returns `{email,sub,expiresAt}` after Google token verification; `GET /updates/latest.json` returns a Tauri manifest, 204 if no signed release exists; `GET /downloads/<numeric-asset-id>` streams only allowed assets from the configured release. Every route requires `Authorization: Bearer <Google ID token>`.
- Authorized email is exactly `kevinjbridgelal@gmail.com`, verified by Google. Issuer/audience/expiry/signature validated on every private request.
- Native config: `src-tauri/update-service.json` with `gatewayUrl`, `googleClientId`, optional `googleDesktopClientSecret`. Missing configuration returns an honest setup-required status, never a placeholder login.
- Native IPC: `get_update_auth`, `sign_in_for_updates`, `sign_out_for_updates`; TS methods `getUpdateAuth`, `signInForUpdates`, `signOutForUpdates`. Return `UpdateAuthStatus {configured:boolean,signedIn:boolean,email:string|null,message:string}`. No tokens cross IPC.
- Existing `checkForUpdates(install)` returns existing UpdateStatus. It requires signed-in auth, refreshes credentials, sends token only to gateway origin, rejects off-origin installer URLs, retains signature/version verification and saved-answer checks.
- Keep both source and assets private. Publishing private release assets is allowed for this update service; no public repository/assets or visibility changes.

## Task 1: Gateway

Owner: gateway agent. Files: `services/update-gateway/**` only.

- [x] Write tests for Google claims/allowlist, unauthorized routes, missing manifests, allowed release assets, redirect credential isolation and streamed downloads.
- [x] Implement Worker with JOSE verification, bounded metadata, fixed GitHub repository, private no-store responses and canonical download URLs.
- [x] Add package, pinned lockfile, Wrangler configuration, secret/deployment instructions; run tests and dry-run bundle.

## Task 2: Native auth and updater

Owner: native agent. Files: `src-tauri/src/**`, `src-tauri/build.rs`, `src-tauri/capabilities/default.json`, `src-tauri/update-service.json`, generated `src/bindings.ts`.

- [x] Add failing tests for callback binding, nonce, credential refresh/sign-out, unconfigured/signed-out statuses and gateway URL boundary.
- [x] Implement Google desktop browser/loopback PKCE flow and profile-scoped vault credentials, single-flight/cancellation handling and bounded requests.
- [x] Register IPC with exact permissions, bind updater requests to gateway, preserve existing installation protections and export bindings.
- [x] Run focused native tests, formatting and compile checks.

## Task 3: App UI, release setup and live configuration

Owner: root. Files: settings UI/tests, `src/lib/tauri.ts`, release configuration/scripts, docs; do not edit native agent files concurrently.

- [x] Add Google sign-in, verified account, sign-out, setup-required messages and authenticated update controls with tests.
- [x] Prepare release metadata and service configuration without exposing credentials; inspect current Cloudflare/Google account setup.
- [ ] Obtain actual OAuth client and deployment URL, configure server-side GitHub read access, deploy gateway and verify unauthorized requests fail.
- [ ] Exercise real Google sign-in with the owner and publish compatible private signed release assets; verify authenticated check/download.
- [ ] Run frontend/release/native/gateway checks, independent review, then build and sign final installers.

## Verification limits

No live success claim until actual Google credentials, configured Worker secrets,
private release assets and the installed app flow have been exercised. Keep a
progress ledger in `.superpowers/sdd/2026-11-05-private-google-updates/`.

## Current acceptance checkpoint

Gateway deployed at https://helios-private-updates.kevinjbridgelal.workers.dev.
Verified: 388 frontend tests, 15 focused native auth tests, 14 gateway tests,
13 release tooling tests; frontend build, native all-target compile, binding/permission
contracts, lint and independent security review. Google client ID and repo-scoped
GitHub secret remain absent, so live sign-in, authenticated download, new signed
installer and private release publication are intentionally still incomplete.
Browser automation is explicitly disabled even with the Google console open;
do not route around that denial.
