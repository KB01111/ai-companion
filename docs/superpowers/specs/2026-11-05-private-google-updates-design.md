# Private updates with Google sign-in

## Requested behavior

Keep the GitHub source repository and release downloads private. Add Google
sign-in in Settings → About so the approved account can check for and install
signed updates. The only authorized Google email is
`kevinjbridgelal@gmail.com`, supplied by the owner on 2026-11-05.

## Recommended implementation

Use the native Google desktop authorization-code flow with PKCE, a single-use
loopback listener, random state and nonce, and the system browser. Request only
`openid email`. Do not embed a confidential OAuth or GitHub credential in the app.
Store refresh credentials only in the existing profile-scoped Windows Credential
Manager. Frontend state exposes the verified email and sign-in state, never tokens.
Include cancellation, expiry handling, refresh and sign-out. Keep chats and local
features available when signed out; update access requires authentication.

Deploy one small Cloudflare Worker as a private update gateway. It verifies
Google ID-token signatures against Google's rotating public keys and checks
issuer, audience, expiration, verified email and the exact allowed account before
serving metadata or installer bytes. An absent/invalid server configuration denies
access. Cache public verification keys according to their lifetime; never make
private downloads available through a public cache or an unauthenticated redirect.

The gateway reads only the configured GitHub repository's releases using a
server-held, repository-scoped read credential. It selects an explicitly configured
release channel so private previews are supported. It serves the release's actual
`latest.json`, signature and installer assets and rewrites download URLs to its
own authenticated download route. Asset IDs, release version, platform, file
name and maximum sizes are validated. No arbitrary upstream URL is accepted.

The app attaches a current Google identity token only to the fixed gateway origin.
Before downloading, reject metadata pointing outside that gateway. Never forward
the token to GitHub, third-party redirects, frontend JavaScript, logs or SQLite.
The existing pinned updater key and signed-version validation remain mandatory.
Authentication does not substitute for verification of installer bytes.

The UI distinguishes signed out, account not allowed, service unavailable,
no signed release published, up to date and update available. Keep the existing
install confirmation and unsaved-answer protection. Sign-out removes local
credentials. Expired or revoked Google authorization asks the user to sign in again.

## Alternatives considered

1. Recommended: native Google desktop sign-in plus a stateless private gateway.
   This uses the existing desktop/vault model and avoids a new account database.
2. Hosted Google OAuth callback with application-owned sessions. This needs
   server-side session/replay storage and more deployment configuration.
3. Direct GitHub sign-in would authorize GitHub downloads without a Google gateway,
   but does not meet the requested Google sign-in experience.

## Required owner configuration

The live service needs an owner-controlled Cloudflare deployment and HTTPS URL,
a Google Cloud **Desktop app** OAuth client ID, and a GitHub credential restricted
to release/contents reads for `KB01111/ai-companion`. Google may require the client
secret for desktop token exchange; such a value is public-client metadata, not
a security boundary. Prefer the documented PKCE flow without it where accepted.
No placeholder client ID or download host may be presented as working sign-in.
Configure server credentials through deployment secrets, never committed files.

New release artifacts must contain the app's pinned-key signatures and metadata.
Do not relabel the existing unsigned previews as compatible signed updates.
Publish only private release assets after validation; do not change repository
visibility or create public download assets.

## Verification

Test state/nonce/PKCE binding, duplicate callbacks, cancellation and timeout;
Google claim rejection and key rotation; exact account authorization; credential
refresh/sign-out and failure cleanup; private metadata/asset authorization;
GitHub redirect credential isolation; cross-origin download rejection; missing
release metadata; and existing signature/version/tamper rejection. Run frontend
and Rust checks, Worker tests and a local authenticated fixture flow before a
signed Windows build. Live Google sign-in and a private downloaded upgrade require
the real owner configuration and user interaction, and must be reported separately.
