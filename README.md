# Helios AI

A desktop AI workspace with a separate floating companion for Windows 11. Press **Alt+Space** from any app, ask something, press **Esc**. It talks to
OpenAI, Anthropic or OpenRouter with **your own API key**, can read and (with your approval) edit files in a folder you
choose, and can run a command in a Windows sandbox (again, only with your approval).

- **Native and small**: Tauri 2 + Rust backend, React 19 frontend in WebView2. No Electron, no bundled browser.
- **Private**: no telemetry, no developer keys, no remote code. API keys live in **Windows Credential Manager**, never in
  files, the database or logs.
- **Careful**: everything with side effects goes through an approval that is bound to the exact action shown to you.
- **Pretty, honestly**: a WebGPU aurora background that reacts to what the assistant is _really_ doing, with a CSS fallback.

> Status: first release candidate. See [What is and isn't verified](#what-is-and-isnt-verified) and
> [Known limitations](#known-limitations) before relying on it.

## Using it

1. Start the app to open the full workspace. **Alt+Space** shows or hides the separate companion (if another
   app already owns Alt+Space, such as PowerToys Run, it falls back to **Ctrl+Shift+Space** and tells you in Settings).
2. **Settings → Providers**: paste an API key for OpenAI, Anthropic or OpenRouter. The key goes straight to Credential
   Manager. A custom endpoint (LM Studio, Ollama, vLLM, any OpenAI-compatible server) can be set per provider; plain
   `http://` is allowed only for loopback addresses.
3. Pick a model, type, press Enter. Both windows keep their own selected conversation and draft, with shared history
   and settings. **Open in app** selects the companion's conversation in the workspace, including an active reply,
   without restarting it. Either view can Stop or resolve an approval; a second send to a busy conversation is refused.
4. Optional: choose a **workspace folder** (the folder button under the composer). The assistant may then list and read
   files inside it. Writing a file always shows you a diff and waits for **Approve**.

Closing either window hides just that window; **Quit Helios AI** in the tray exits the app. Tray left-click and
ordinary reopen show the workspace. The tray's **Open companion window** action and the shortcut show the companion.
Escape and optional hide-on-blur apply to the companion; pinning affects only the companion. Windows autostart stays
quiet in the tray, including a second `--autostart` launch while the app is already running.

The workspace has persistent conversation navigation, with a keyboard-accessible drawer below 960px. Settings is a
dedicated workspace view: General, Providers, Commands, Appearance, Data and About. Back to chat or Escape restores
the composer and its draft. Companion Settings opens that workspace view.

### Approvals

| Action                                        | Needs approval?                                                       |
| --------------------------------------------- | --------------------------------------------------------------------- |
| List a folder / read a text file in workspace | No (reads inside the workspace). Sensitive names (`.env`, keys) ask.  |
| Write or overwrite a file                     | **Always**, with a diff. Refused if the file changed since the diff.  |
| Run a sandboxed command                       | **Always**, showing the exact command line and the sandbox's limits.  |
| Change the app's own settings or theme        | These are interface actions the app performs itself, not file access. |

An approval is bound to a hash of the validated parameters, can be used once, and expires after 5 minutes. The Rust
backend is the final authority: the UI only relays your click.

### Sandboxed commands (Settings → Commands)

The assistant can ask to run **one command line** and read what it prints.

- **Process container** (default, recommended): the workspace is **read-only**, the only writable place is a private
  scratch folder that is deleted afterwards, other folders are denied, there is **no network**, and the environment is
  minimal (nothing is inherited from you, so keys in your own environment cannot leak into command output).
- **Isolation session** (opt-in): a separate Windows user session that cannot see your workspace. The sandbox library
  cannot restrict its network, so a command there **can reach the internet**. The approval card says so.

Built on Microsoft's [MXC](https://github.com/microsoft/mxc) (`mxc-sdk`). Limits worth knowing: `cmd /c dir` and
PowerShell do not run inside the process container on the machine this was tested on (use `cmd /c for %f in (*) do @echo %f`
or the file tools). There is deliberately **no unrestricted shell** and no general computer control.

## Building and running

Requirements: Windows 11, [Node.js](https://nodejs.org) 22+, [pnpm](https://pnpm.io) 11, Rust **1.95** (pinned in
`src-tauri/rust-toolchain.toml`), the Visual Studio C++ build tools, and WebView2 (already part of Windows 11).

```bash
pnpm install
pnpm tauri dev            # app with hot reload
pnpm tauri build          # release build + MSI and NSIS installers
```

Installers are written to `src-tauri/target/release/bundle/`. They are **unsigned** unless you configure signing, so
SmartScreen will warn.

### Development tooling (debug builds only)

`pnpm tauri:dev` additionally enables two optional Cargo features. A `compile_error!` makes them impossible in a
release build, and CI checks the release binary for their markers.

- `devtools`: [CrabNebula DevTools](https://crabnebula.dev/devtools) (IPC calls, spans, logs). It prints a dashboard URL
  on start; the dashboard is a hosted web app that connects to the local instrumentation.
- `mcp-bridge`: lets an AI coding agent inspect and drive the running app through the
  [Tauri MCP server](https://github.com/hypothesi/mcp-server-tauri) (configured in `.mcp.json`, installed as a pinned dev dependency). It listens on `127.0.0.1:9223` only.

### Portable / isolated data

Set `HELIOS_AI_DATA_DIR` to an **absolute** folder to keep the database and sandbox scratch space there instead of
`%APPDATA%\dev.aicompanion.app`. A relative path is refused. The E2E tests use this so they never touch your real data.
Credentials stay in Credential Manager either way. Tests that save or delete keys must also set
`HELIOS_AI_CREDENTIAL_NAMESPACE` to a unique ASCII letter/digit/hyphen/underscore value (1–80 characters).
It isolates the credential service without falling back to the default user's keys.
See [local data and recovery](docs/data-recovery.md) for backup, restore, reset, diagnostics, and isolated cleanup.

## Quality gates

| Check                               | Command                                                                                                   |
| ----------------------------------- | --------------------------------------------------------------------------------------------------------- |
| Types (TypeScript 7, native `tsc`)  | `pnpm typecheck`                                                                                          |
| Lint / format                       | `pnpm lint` / `pnpm format:check`                                                                         |
| Unused code and dependencies (Knip) | `pnpm knip`                                                                                               |
| Frontend tests (Vitest + RTL)       | `pnpm test`                                                                                               |
| Rust format / lints                 | `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings` (in `src-tauri`) |
| Rust tests (cargo-nextest)          | `pnpm test:rust`                                                                                          |
| Advisories, licences, sources       | `pnpm deny` (cargo-deny)                                                                                  |
| End-to-end, real app (WebdriverIO)  | `pnpm tauri build --no-bundle && pnpm e2e`                                                                |
| TypeScript bindings are current     | `pnpm bindings` then `git diff src/bindings.ts`                                                           |

Git hooks (Husky): `pre-commit` runs lint-staged (ESLint, Prettier, rustfmt on staged files); `pre-push` runs the type
check and tests. CI (`.github/workflows/ci.yml`) runs all of the above on Windows, then builds the installers.
Dependency updates arrive as Renovate pull requests (`renovate.json`).

## Signed updates

The updater is **off** in default local/PR builds. Production preparation uses a separately configured
real updater public key and Authenticode identity, fails closed if either is missing, verifies both
signature types and uploads prepared artifacts without publishing. About separates checking from
explicit installation confirmation; unsaved answers block restart and failed downloads can be retried.
See [release preparation and qualification](docs/release-qualification.md) for the exact stable endpoint,
protected runner configuration, mandatory live-provider/sandbox checks and owner installation gates.
No production keys or signed installed acceptance are currently supplied. Attribution provenance and
fresh hosted billing/spending failures remain public-release blockers.

## Security model, in short

- The webview loads only local files. The CSP allows no remote scripts or connections (`connect-src ipc:`); the
  webview cannot make network requests at all. Only Rust talks to providers.
- Tauri capabilities grant only the two local windows the app's own commands and individual required plugin calls; a test fails if
  the capability file and the registered commands drift apart, or if file-system, shell, HTTP or opener access appears.
- File access is confined to the chosen workspace (no `..`, UNC paths, alternate data streams, reserved device names or
  link escapes), re-checked at execution time, and writes are atomic.
- Errors, logs and the audit trail are redacted (key-shaped strings, bearer tokens). The audit log records what was done,
  never file contents or command output.
- Provider calls go through a per-provider **circuit breaker and rate limiter** (from `tokio-prompt-orchestrator`) so a
  provider outage or a runaway loop cannot hammer an API. A wrong API key does not count as an outage.

More detail, including the reasoning behind each decision: [docs/architecture.md](docs/architecture.md).

## What is and isn't verified

Current two-window source, native E2E evidence and remaining hardware/live-provider limits are recorded in
[desktop workspace verification](docs/verification-2026-11-02.md). Earlier baseline results below remain historical.

The list below records the original development baseline, not production acceptance for the
current release branch. Current release gates, fresh hosted billing failure and outstanding signed
installed/live-provider/native acceptance are documented in
[release qualification](docs/release-qualification.md).

Verified by running it on the development machine (Windows 11, AMD RDNA 3 GPU, WebView2 156):

- **Rust**: 179 tests via cargo-nextest in the default run: unit tests, runtime tests against mock provider servers for
  OpenAI Chat, Anthropic Messages and OpenRouter, and **real process-container runs** (network blocked, workspace
  read-only, output capped, timeout and cancel). Two more are opt-in because they touch the machine (`cargo nextest run
--run-ignored ignored-only`) and both pass: a real **Windows Credential Manager** round trip, and a real **isolation
  session** command (about 7 s). Clippy with `-D warnings` on default and on all features, `cargo fmt`, `cargo deny`
  (advisories, bans, licences, sources all ok), and a release build with **zero warnings**.
- **Frontend**: 222 Vitest tests (25 files), `tsc` 7.0.2 on the app, the worker and the E2E projects, ESLint with no
  errors or warnings, Prettier, Knip.
- **End to end, on the real release binary** (`pnpm e2e`, WebdriverIO through tauri-driver and Edge WebDriver, isolated
  data folder): 3 of 3 pass: the launcher starts, a first message with no provider configured gets the clear
  "Choose a provider and model" reply (this exercises the Send button, the window growing, IPC and the Rust backend),
  and Settings → Commands shows the sandbox.
- **The dev app driven by hand** (WebView2 debugging port, real mouse and keyboard events, a loopback mock of an
  OpenAI-compatible API): WebGPU rendering in a worker at 60 fps on the GPU (shader compiled, no fallback needed), a
  streamed reply, a sandbox approval, **Approve** and **Reject** each end to end, and a model list from a custom
  endpoint. Doing this found and fixed real bugs that all the automated tests had missed; they are listed in
  `docs/architecture.md`.
- Both installers (MSI 12.0 MiB, NSIS 9.9 MiB) build; `pnpm tauri build` exits 0.

**Not verified**, so treat as untested:

- Real provider APIs with real keys (only mock servers were used), and Anthropic and OpenRouter streaming against the
  live services.
- **Installing** the MSI or NSIS package and running the installed app: the installers were built but not installed. The
  release binary itself was launched and tested.
- The global shortcut and its conflict fallback, the tray, autostart and native notifications on a clean machine;
  multi-monitor and mixed-DPI placement; WebGPU on GPUs other than AMD RDNA 3; the updater.
- The MCP servers (`.mcp.json`): both start from the pinned local install and answer an MCP `initialize` request in
  1 to 2 seconds, but no AI client was used to drive the app through them. (The first configuration, `npx -y`, failed
  to connect in time in the build session because it had to download them; they are dev dependencies now.)
- The GitHub Actions workflow and Renovate have never run (no repository yet). The workflow's pinned action SHAs were
  checked against GitHub's tags, and `renovate.json` passes Renovate's strict validator.

## Attachments and research

Owned attachments, local document observations, explicit primary-display screenshots, native/fallback vision and Tavily Search/Extract are available from the composer. See [setup, limits and privacy](docs/attachments-and-research.md). Capability services use separate credentials from chat providers.

Native dictation, selected-agent voice conversations, Realtime read-aloud and versioned image generation/editing are available in both composers. See [voice and image setup, controls, limits and privacy](docs/voice-and-images.md).

The shared **Context** control manages projects and scoped knowledge, assistant presets, approved memories and temporary chats in both windows. See [projects, privacy and long-context handling](docs/projects-and-context.md).

## Known limitations

- **Rig 0.44, not newer**: Rig 0.45+ needs Rust 1.97.1; this project builds on 1.95. Rig Cassette (record/replay for
  Rig) has the same requirement, so it is not used. See `docs/architecture.md`.
- **SQLx not used**: it cannot share a build with `rusqlite` (both link the native `sqlite3` library with incompatible
  `libsqlite3-sys` ranges). A test compiles every SQL statement against the migrated schema instead.
- **No unrestricted shell or automatic computer control**. Screenshot attachment is an explicit composer action.
- The assistant's command sandbox cannot run `dir` or PowerShell (see above), and the isolation session has open network.
- One application instance, independent workspace/companion chats with shared history, English UI only.
- The WebdriverIO Tauri service leaves its `tauri-driver` and `msedgedriver` processes running after a local `pnpm e2e`.
  Stop them with `Stop-Process -Name tauri-driver,msedgedriver` (CI machines are discarded anyway). It also downloads the
  matching Edge WebDriver from Microsoft on first use.

## License and dependency notices

The application is MIT licensed; see [LICENSE](LICENSE). Dependency licences remain their owners' terms.
Run `pnpm notices` after `pnpm install --frozen-lockfile` and `cargo fetch --manifest-path src-tauri/Cargo.toml`
to reproduce the JavaScript and Rust inventories and bundled licence texts in `THIRD-PARTY-NOTICES.txt`.
The Rust inventory conservatively includes build, development and optional feature dependencies for Windows x64.
See [dependency security](docs/dependency-security.md) for the audit policy and any dated exceptions.
Public distribution additionally requires `pnpm notices:release`; two upstream notice-provenance
gates currently require resolution, as documented in the [notice-source cache](scripts/notice-sources/README.md).

The Helios rename retains the legacy application ID, database and vault service for upgrades. `HELIOS_AI_*` environment variables are preferred; legacy `AI_COMPANION_*` names remain aliases. Conflicting aliases are refused. See [upgrade compatibility](docs/upgrade-compatibility.md) for the frozen installer identities and remaining installed qualification.
