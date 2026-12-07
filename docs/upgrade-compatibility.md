# Helios AI 0.3.8 upgrade compatibility

The visible application, windows, tray, notifications and shortcuts use **Helios AI**. The
JavaScript and Rust package and Windows executable are `helios-ai`; the Rust library is
`helios_ai_lib`. The original artwork, aurora, typography, layout and icons are retained.
Interactive accents are dark blue, with readable foregrounds and separate blue link/focus
tokens for contrast in each theme.

The following identifiers are deliberately frozen for existing installations:

| Identity                                   | Preserved value                                                    |
| ------------------------------------------ | ------------------------------------------------------------------ |
| Tauri identifier / default profile folder  | `dev.aicompanion.app`                                              |
| Database filename                          | `companion.db`                                                     |
| Credential Manager service                 | `ai-companion`                                                     |
| Isolated credential service                | `ai-companion:profile:<namespace>`                                 |
| MSI UpgradeCode                            | `6906263a-1465-5ece-9ee2-904b8e8e12c4`                             |
| NSIS uninstall subkey                      | `Software\Microsoft\Windows\CurrentVersion\Uninstall\AI Companion` |
| Installer location key                     | `Software\aicompanion\AI Companion`                                |
| Autostart Run / StartupApproved value name | `AI Companion`                                                     |
| Release runner label                       | `ai-companion-release`                                             |

The old MSI UpgradeCode was captured before the rename using `tauri inspect wix-upgrade-code`
and checked against the existing generated `main.wxs`. Existing generated NSIS output confirmed
the old publisher, uninstall key, install-location key and `ai-companion.exe` binary name.
The [pinned installer templates](../src-tauri/installers/README.md) document the migration code.

The updater checks the configured private update gateway endpoint from
`src-tauri/update-service.json`:
`<gatewayUrl>/updates/latest.json` (deployed at
`https://helios-private-updates.kevinjbridgelal.workers.dev/updates/latest.json`). The gateway
validates and proxies signed release assets from `KB01111/ai-companion` while keeping the pinned
updater public key and `requireSignedVersion` verification unchanged. See
[private Google updates](private-google-updates.md).

`HELIOS_AI_*` environment variables are preferred. Existing `AI_COMPANION_*` variables remain
aliases, including profile isolation, credential namespaces, E2E settings and explicit release
test opt-ins. A single shared native resolver compares both spellings before choosing a value;
equal values are accepted and different values fail with variable names only. The E2E launcher
uses the same contract through its shared tooling resolver, validates inherited conflicts before
launch, and passes equal aliases for its unique owned profile. Neither path falls back to the
default vault when an isolated namespace is supplied.

Qualification still requires a disposable Windows account or VM with the old 0.1.0 installer:
upgrade each installer type, check history/settings/credentials, existing or removed shortcuts,
autostart enabled/disabled in the app and Task Manager, ordinary/quiet relaunch, then uninstall.
No default-user installation or Credential Manager mutations are performed by source/build
verification. Signing and live-provider acceptance require real owner credentials.
