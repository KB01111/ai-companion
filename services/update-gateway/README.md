# Private Helios update gateway

Cloudflare Worker for the private `KB01111/ai-companion` repository. Every route
requires a Google ID token issued to the configured desktop OAuth client and the
verified account `kevinjbridgelal@gmail.com`. No other email can be authorized by
changing deployment variables. Missing configuration denies access.

## Configure and deploy

From this directory, use Node 22 or newer:

```powershell
npm ci --ignore-scripts
npm test
npm run bundle
```

Set `GOOGLE_CLIENT_ID` in the Worker variables to the actual Google **Desktop app**
OAuth client ID (ending `.apps.googleusercontent.com`). It is public client
metadata. Keep `ALLOWED_EMAILS` exactly as committed. `RELEASE_CHANNEL` must be
`preview` (includes prereleases) or `stable` (excludes prereleases). Draft releases
are always excluded. The repository is fixed in source; clients cannot choose it.

Configure `GITHUB_TOKEN` as a Cloudflare secret using
`npx wrangler secret put GITHUB_TOKEN`. Use a fine-grained token restricted to
`KB01111/ai-companion`, **Contents: read** only. Never put it in Wrangler variables,
source, desktop settings, or shell command arguments. A local `.dev.vars` file is
ignored. Do not enable request header/body logging or public response caching.

After configuring the actual account and secrets, deploy with `npx wrangler deploy`.
No deployment or account provisioning is performed by the test/bundle commands.
The desktop's `gatewayUrl` is the resulting HTTPS Worker origin. Set the desktop's
`googleClientId` to exactly the same actual client ID. Authentication responses and
installer bytes use `Cache-Control: private, no-store`; there is no browser CORS
access or unauthenticated redirect endpoint.

## Private release contract

Among the most recent ten repository releases in GitHub's API order, the first
compatible release is selected. Publish the following **private** assets together:

- Tag `v<version>` with a matching semver `version` in `latest.json`.
- `Helios.AI_<version>_x64-setup.exe` (at most 512 MiB). Prepared release assets
  use dots in place of local Tauri output filename spaces to match GitHub uploads.
- The installer's exact `.sig` file (at most 8 KiB).
- `latest.json` (at most 64 KiB), with `version`, ISO `pub_date`, optional `notes`,
  and exactly one platform, `windows-x86_64`. Its `signature` must equal the `.sig`
  file after trimming, and `url` must name that exact installer under
  `https://github.com/KB01111/ai-companion/releases/download/v<version>/`.

The service requires an actual matching signature asset; it never invents or
relabels existing unsigned previews. The desktop still cryptographically checks
the signature with its pinned updater public key and requires a signed version.
The Worker validates the release/asset relationships and bounded metadata, rather
than verifying a whole installer in memory. A compromised repository writer can
cause unavailable/tampered downloads; the desktop signature check remains the
final trust boundary.

## Routes

- `GET /session`: `{email, sub, expiresAt}` (Unix seconds).
- `GET /updates/latest.json`: compatible Tauri manifest with its download URL
  rewritten to this origin, or HTTP 204 if no compatible signed release exists.
- `GET /downloads/<numeric asset ID>`: streams only the currently selected
  installer's bytes. Other asset IDs return 404, including signature/metadata IDs.

401 means sign-in required/invalid token; 403 means a valid Google token belongs to
an unapproved or unverified account; 503 means deployment configuration is
missing or Google's identity key service is unavailable; 502 means GitHub/metadata transport failed. No upstream error or token is
included in responses. Clients must handle an update disappearing between check
and download by checking again. Downloads are streamed with a 30-second upstream
request deadline and exact approved byte-count enforcement; failed/truncated
streams must never be installed. API redirects are followed manually only to the
exact HTTPS hosts `release-assets.githubusercontent.com` and
`objects.githubusercontent.com`, with no credentials on CDN requests.

Tests use actual locally signed RS256 JWTs and injected key resolvers/transports;
production always uses Google's remote rotating JWKS. Live Google sign-in,
Cloudflare deployment, private GitHub permissions and installed updates require
owner configuration and separate verification.
