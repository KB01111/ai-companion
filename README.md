<img src="docs/brand/helios-logo.svg" alt="" width="72" height="72">

# Helios AI

Helios AI pairs a desktop workspace with a floating **Alt+Space** companion for Windows 11. Keep separate chats and drafts open in each window while sharing history and settings.

**This is a development build.** Release preparation still requires signing, installed upgrade and rollback, and live service acceptance. See [release qualification](docs/release-qualification.md) for the required checks.

## Use

1. Open **Settings → Providers**, configure OpenAI Responses, Anthropic, OpenRouter, a local OpenAI-compatible server, **Local AI** (an Unsloth model that runs on this PC, installed with one click; see [Local AI](docs/local-ai.md)), or **Accounts** (your own ChatGPT, Claude, Grok or Meta AI sign-in through [CLIProxyAPI](https://github.com/router-for-me/CLIProxyAPI), which the app can install and run for you with one click or you can run yourself), then select a model. API keys stay in Windows Credential Manager. A custom destination never receives another service's key automatically.
2. Configure optional services separately: Tavily search/extract, OpenAI vision, transcription, Realtime speech and image generation/editing. Missing configuration disables only that capability and explains setup. Vision needs an explicitly selected supported model. Shared defaults are `gpt-transcribe`, `gpt-realtime-2.1-mini`, and `gpt-image-2.5-sunburst`; actual provider availability remains a live-service gate.
3. Use the workspace, or press **Alt+Space** for the companion. A conflicting shortcut falls back to **Ctrl+Shift+Space** with guidance. **Open in app** follows the same active conversation without restarting work. Both windows can Stop or resolve the exact same approval; a conversation admits one operation at a time.
4. Optionally select a workspace folder, attach owned files, capture a screenshot explicitly, search/extract, dictate, start voice, or generate/edit an image. Workspace grants, provider credentials, knowledge sources and automation target grants are separate permissions.

### Using the floating companion

![Floating pill with Open chat, Recent chats and Hide pill controls](docs/images/companion-overlay/pill.png)

Drag the pill anywhere on screen. The left button opens your chat. A new chat starts as a single line and expands when you send a message. The middle button opens **Recent chats** so you can pick up an earlier conversation. **Esc** closes an open menu or drawer first, then returns the chat to the pill.

Use the right button to hide the pill until you next open the companion. Press **Alt+Space** or choose **Open companion** in the workspace to bring it back. To skip the pill on dismissal, turn off **Keep the floating pill on screen** in **Settings → General**.

Preview the [single-line composer](docs/images/companion-overlay/bar.png), [expanded chat](docs/images/companion-overlay/conversation.png) and [full workspace](docs/images/companion-overlay/main.png). All four images in this section were captured in Chrome with simulated desktop commands and sample conversations.

Closing the workspace hides it. Choose **Quit Helios AI** from the tray to exit. Hidden native work continues unless its explicit stop-on-hide option applies. Temporary chats are removed only after their work, voice, external sessions and automation resources have stopped. In Settings, **Back to chat** or Escape restores the draft.

## Capabilities

- Durable conversations, branches, archive/pin, search and paged history; projects, reusable presets, knowledge observations and approval-gated memories. Presets constrain actual tool names and schema budgets.
- Owned text/document/PDF/image attachments, OCR and local observations, with explicit external vision where needed. See [attachments and research](docs/attachments-and-research.md).
- Dictation, selected-agent voice, Realtime read-aloud, local recording controls and immutable generated/edited image versions. Paid actions have explicit previews. See [voice and images](docs/voice-and-images.md).
- Optional MCP stdio and HTTPS connectors, per-tool enablement, scope-bound vault credentials, OAuth PKCE and persistent conversation-owned sessions. Every invocation needs exact approval; remote annotations and output confer no authority.
- Three agent engines: the **Helios harness** (default; a durable agent loop whose every tool still runs inside Helios, behind the normal approvals), **Prime** (contained, approval-gated; answers attachments, voice, schedules and anything the harness cannot run) or your own **Pi** agent (`pi --mode rpc`; opt-in, read-only by default, runs outside Helios approvals). See [the harness engine](docs/harness-engine.md) and [architecture](docs/architecture.md#engines-the-helios-harness-prime-and-the-users-own-pi).
- **Interface blocks**: the model can answer with tables, figures, charts and clickable choices rendered with [OpenUI](https://github.com/thesysdev/openui) from a fixed component library; they cannot run code. Toggle in Settings > Agent.
- Local schedules run while the app is running, using the selected native agent and normal approvals. Downtime offers one catch-up; interrupted or uncertain work pauses for inspection and is never replayed automatically. Scheduled file writes show the canonical proposed diff.
- Optional controlled automation in **Settings → Commands**: install the pinned managed browser, start an explicit HTTPS target, or refresh and grant a specific Windows window. Inspect controls/screenshots, preview a typed action, approve it, and **Stop and revoke** at any time. Rig sees only granted targets and the preset's allowed tools.

### Controlled automation boundaries

The optional browser is Chrome for Testing, isolated from personal browsers in a fresh owned user-data directory, with its sandbox enabled and downloads denied. The compiled version, archive SHA256 and every installed file hash are pinned in [the runtime lock](src-tauri/browser-runtime.lock.json). Installation downloads directly from Google's official archive only after your action; it never attaches to an existing browser session.

Browser navigation is limited to a selected public HTTPS origin, with no URL credentials, query strings, fragments, local/internal schemes, frames or shadow roots. Supported actions are observation, same-origin navigation, control clicks and text insertion. Native actions use a bounded Windows UI Automation helper in the same application binary, with process creation identity, window identity and runtime element IDs. It has no UIAccess/elevation and no generic script, CDP method, terminal or browser-session escape.

Grants are volatile, conversation-owned and expire after 15 minutes. Every mutation needs a one-use exact approval, rechecks the current observation before acting, and reobserves afterward. Changed targets, focus, navigation, cancellation or revocation invalidate stale actions. Sign-in, password, credential, payment, security and Helios's own authority surfaces are refused and handed to you. This conservative policy can refuse an entire page/window containing protected controls. Screenshots stay local in the target panel; normal Rig observations contain control metadata and do not automatically upload images to vision. Native capture uses only the selected window's client rendering; unsupported capture has no desktop fallback. Action history is bounded; direct decisions record only approval hashes and fixed metadata in the owning audit log.

### Files and sandboxed work

Text entry rechecks the exact focused control after focus handlers run. Unexpected browser targets remain paused and stop the session; only the selected page resumes after its guards are installed. Expired or failed grants release capacity after actual cleanup, retaining only bounded chat-owned history. These policies have source/protocol-fixture evidence; actual browser/UIA runtime acceptance remains unverified.

Workspace reads are confined and rechecked; sensitive filenames ask first. Writes always show a diff and are refused if the underlying file changes after preparation. Approved commands use Microsoft's process container: read-only granted input, private writable scratch, no network and a minimal environment. The optional isolation-session command backend has a different, explicitly disclosed networking policy; there is no unrestricted shell fallback.

The optional Python runtime runs in a strict Windows process container with memory, process, network and filesystem limits. Its compatibility check must pass before analysis and schedules can run. The signed release workflow runs a native test that generates all eight output formats. See [local analysis and artifact versions](docs/analysis-runtime.md).

## Code quality

Code Quality (Tauri + React): Use [Biome](https://biomejs.dev/) (or ESLint + Prettier) alongside `cargo clippy` and [Husky](https://typicode.github.io/husky/) to keep your TypeScript IPC payloads and Rust commands clean.

This project takes the ESLint + Prettier route:

- **TypeScript/React:** `pnpm lint` (typed ESLint) and `pnpm format:check` (Prettier); `src/bindings.ts` is generated by tauri-specta from the Rust commands, so IPC payload types cannot drift (CI diffs it).
- **Rust:** `pnpm lint:rust` runs `cargo clippy --all-targets --all-features -- -D warnings`.
- **Husky:** `pre-commit` runs lint-staged (ESLint, Prettier, rustfmt on staged files); `pre-push` runs typecheck, lint and tests, plus clippy when `src-tauri` or the bindings changed.

## Build and verify

Windows 11, Node 22.19+ (the Helios harness needs it), pnpm 11, Rust **1.95**, Visual Studio C++ build tools, WebView2 and `protoc` are required. Run `./scripts/setup-protoc.ps1` in your PowerShell session before building to configure the pinned protobuf compiler for LanceDB. Tauri/React remain in place; Rig stays on **0.44**, windows-rs on **0.62**, and MCP SDK on patched **1.4.0**.

```sh
pnpm install --frozen-lockfile
pnpm tauri dev
pnpm build
pnpm exec vitest run --maxWorkers=4
pnpm lint
pnpm test:release
pnpm test:harness
pnpm notices
pnpm test:notices
pnpm audit --prod
```

`pnpm build` regenerates the third-party notice bundle before building; unchanged inputs (lockfiles, `src-tauri/Cargo.toml`, notice sources, generator scripts) skip regeneration via the git-ignored `.notices-cache.json`, `pnpm notices --force` bypasses it, and `pnpm notices:release` always regenerates. The bundle is generated output; the lockfiles and verified notice sources are tracked in Git.

From `src-tauri`:

```sh
cargo nextest run --build-jobs 4 --test-threads 4
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --jobs 4 -- -D warnings
cargo deny check
cargo test --lib export_bindings
```

`pnpm tauri build` produces MSI and NSIS packages. Normal builds include private signed updates in Settings → About, gated by configured Google sign-in. See [private Google updates](docs/private-google-updates.md) for the deployed gateway and remaining live setup. Update artifact generation requires the private signing key. Default local/PR installers remain unsigned. See [Copilot key and signed updates](docs/copilot-key.md) for identity-enabled installers and signing. `pnpm tauri:dev` enables debug-only DevTools/MCP instrumentation; release builds reject those features. Native GUI/E2E is a separate opt-in qualification step. Fixtures and compilation do not establish installed, browser/UIA, visual, live-service or hardware acceptance.

Set `HELIOS_AI_DATA_DIR` to an absolute isolated profile for experiments. Credential-writing tests must also use a unique `HELIOS_AI_CREDENTIAL_NAMESPACE`; legacy aliases are conflict-checked. Existing `dev.aicompanion.app`, `companion.db`, credential service and MSI UpgradeCode are preserved. See [upgrade compatibility](docs/upgrade-compatibility.md) and [data recovery](docs/data-recovery.md). Restores clear workspace/tool approvals, disable MCP connectors, pause schedules and discard volatile automation authority before reuse. Backups contain conversation data, not vault keys.

## Release status

No telemetry, analytics, billing or automatic conversation uploads are added. The optional [vector store](docs/vector-storage.md) and the opt-in [knowledge base](docs/knowledge-base.md) built on it keep embeddings locally and syncs only explicitly submitted vector records when Qdrant Cloud is configured. The approved Google account authorizes private update downloads only. Explicit configured services and approved connectors/actions can contact their configured destinations. Keys, OAuth refresh credentials and verifiers remain in the native backend and profile-scoped credential storage; external tool results remain untrusted.

The [signed preparation workflow](.github/workflows/prepare-release.yml) requires real Authenticode/updater signing material and private update configuration, and uploads prepared artifacts without publishing. Do not invent keys or treat an unsigned package as signed acceptance. Public distribution requires verified attribution from `pnpm notices:release`. See [dependency security](docs/dependency-security.md) and [release notes](docs/RELEASE_NOTES.md). Merging to `master` automatically patch-bumps the version, tags it, builds the installers and publishes a Private Preview pre-release (see [automatic releases on merge](docs/ci.md#automatic-releases-on-merge-githubworkflowsreleaseyml)).
