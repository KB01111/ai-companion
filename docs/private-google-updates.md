# Private Google sign-in and updates

The source repository and release files remain private. Helios signs in with Google
through the system browser and accepts only the verified account
`kevinjbridgelal@gmail.com`. Refresh credentials stay in profile-scoped Windows
Credential Manager entries. Sign-out cancels pending sign-in/refresh work and
deletes the local credentials. No account tokens are returned to the frontend.

## Current deployment

The gateway is deployed at
`https://helios-private-updates.kevinjbridgelal.workers.dev` in Kevin's Cloudflare
account. Anonymous session, update-list and download requests return HTTP 401
with private/no-store cache controls. The Worker has no Google client ID or
repository credential yet; **live sign-in and authenticated downloads are not
configured or verified**. `src-tauri/update-service.json` deliberately keeps the
Google client ID empty, and the app shows setup required rather than a fake login.

The browser/Chrome controls in the desktop app were visually enabled, but the
browser automation service continued to return `Local browser use is disabled in
Work settings`, including after a fresh tool session. No unrelated permissions
were changed and this restriction was not bypassed through native Chrome control.

## Finish Google setup

1. Open Google Cloud Console → Google Auth Platform → Clients in the intended
   owner-controlled project. Configure the consent screen for Helios AI with only
   OpenID/email scopes, and include Kevin as a test user where required.
2. Create an OAuth client of type **Desktop app**, named **Helios AI Desktop**.
   Desktop apps use the browser authorization-code flow with PKCE and a loopback
   redirect; do not substitute a Web application client.
3. Put the actual public client ID into `googleClientId` in
   `src-tauri/update-service.json` and `GOOGLE_CLIENT_ID` in the Worker variables.
   Keep `gatewayUrl` set to the deployed gateway above.
4. If Google's desktop token exchange requires the generated desktop client secret,
   set `googleDesktopClientSecret` to that desktop-client value. Desktop client
   metadata cannot be treated as confidential; PKCE and token validation are the
   security controls. Never use a confidential web/server OAuth client secret here.

The client ID is public and may be supplied in chat. Do not paste access tokens,
refresh tokens or GitHub credentials into chat or source-controlled files.

## Connect private GitHub releases

Create a fine-grained GitHub token restricted to `KB01111/ai-companion` with
**Contents: read**. This permission covers repository contents as well as releases;
do not reuse the CLI's broader personal credential. From `services/update-gateway`,
enter that token directly into the masked secret prompt:

```powershell
npx wrangler secret put GITHUB_TOKEN
```

Redeploy with the real `GOOGLE_CLIENT_ID` configured. The server keeps the GitHub
credential; the app sends only its current Google ID token to the fixed gateway
origin. The Worker does not forward Google tokens upstream or GitHub authorization
to redirected asset CDN hosts. Responses cannot be publicly cached. Access is
denied for other Google accounts, invalid/expired tokens or missing configuration.
Google key-service outages return a service error rather than revoking local login.

## Release and installation

Release preparation refuses missing or unsafe gateway/Google configuration. It
retains the pinned updater key and signed-version requirement. Prepared assets
normalize spaces to dots before constructing `latest.json`, matching GitHub's
release naming. See the [gateway contract](../services/update-gateway/README.md)
for the exact installer, signature and metadata requirements.

Build/sign a new version after actual configuration is present. Use a new private
prerelease rather than overwriting the old unsigned preview assets. The gateway's
preview channel can read compatible non-draft prereleases. It returns no release
when the required metadata/signatures are absent. The app still verifies installer
bytes and the signed version before installation.

The installed 0.2.1 build needs one manual installation of the Google-enabled build.
Thereafter use Settings → About → Sign in with Google → Check for updates. Confirm
installation only after saving or discarding unsaved answers. Chats and other
local features continue to work while signed out.

## Verification and remaining live steps

Native tests cover PKCE/state/nonce, single-use callbacks, cancellation, refresh,
vault profile separation, sign-out races, bounded metadata, origin restrictions
and service errors. Gateway tests use real RS256 signatures and key-rotation,
account/claim rejection, private assets and redirect fixtures. UI tests cover
sign-in/sign-out, failed-status retry, late-result cancellation and install retry.

Actual Google consent/login, real repository-scoped credential permissions,
authenticated deployed asset download and an installed private update remain
required before claiming end-to-end acceptance. No replacement installer with
placeholder authentication has been shipped.

References: [Google desktop OAuth](https://developers.google.com/identity/protocols/oauth2/native-app),
[Google OpenID Connect](https://developers.google.com/identity/openid-connect),
[Tauri updater](https://v2.tauri.app/plugin/updater/).
