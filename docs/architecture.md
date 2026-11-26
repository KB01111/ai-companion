# Architecture

Helios AI is a Tauri 2 desktop app. **Rust owns everything that matters** (credentials, files, persistence, the agent
loop, approvals, the sandbox); the React frontend is a thin, typed view that cannot reach the network or the file system
on its own.

```
┌──────────────────────────── WebView2 (local files only, strict CSP) ────────────────────────────┐
│  React 19 · assistant-ui (chat) · local interface actions · WebGPU aurora (worker)       │
└───────────────▲───────────────────────────────────────────────────────────────┬───────────────┘
   typed events │ Channel<AgentEvent>                  typed commands (tauri-specta, ACL-scoped)  │
┌───────────────┴───────────────────────────────────────────────────────────────▼───────────────┐
│ commands/  app · chat · conversations · providers                                               │
├─────────────────────────────────────────────────────────────────────────────────────────────────┤
│ agent/runtime    run loop (Rig) · history · frontend tools · cancellation · retries             │
│ agent/providers  Rig clients (OpenAI, Anthropic, OpenRouter, Accounts) · breaker + rate limiter │
│ agent/permissions approvals: one-shot, hash-bound, expiring                                     │
│ agent/tools      list/read/write (workspace-confined) · run_sandboxed_command (mxc-sdk)         │
├─────────────────────────────────────────────────────────────────────────────────────────────────┤
│ security  paths · endpoint · redaction · secrets (Credential Manager)                           │
│ storage   SQLite (rusqlite), versioned migrations · settings · audit                            │
│ windows   companion window · global shortcut · tray                                             │
└─────────────────────────────────────────────────────────────────────────────────────────────────┘
```

## The agent run

One `start_run` call per user message. The frontend picks the `runId` itself, so **Stop works even before `start_run`
has returned** (a cancel that arrives early is remembered for a minute).

1. The backend validates ids, loads the conversation, reads the key from Credential Manager, and persists the user
   message and an in-progress assistant message in one transaction. The history is **rebuilt from the database**
   (walking the parent chain of the branch), so a stale or forged client-side history can never reach the model.
2. Rig's agent streams the reply. Text deltas, tool proposals, usage and the terminal event are published as a
   versioned (`v: 1`), contiguous-`seq` event stream over a Tauri `Channel`.
3. A tool call goes through `prepare` (validate and canonicalise the arguments, decide whether approval is needed), then,
   if gated, an approval, then `execute` from the _prepared_ parameters only, re-checking every precondition because the
   world may have changed while the user was deciding.
4. The run ends with an authoritative `parts` list that the UI prefers over its streamed copy, so nothing is dropped or
   doubled. The assistant message is finalised even when the window was hidden or the run was interrupted; messages
   still marked running at startup are recovered as incomplete.

Failure handling: transient provider errors (network, timeout, 5xx, 429) are **retried only before any output was
produced** (after that, retrying would duplicate text); a stream that is quiet for 120 s is aborted, except while a tool
is waiting for the user; shutdown cancels active runs and waits for them (bounded).

### Shipping runtime (Prime) and the test-only reference harness

The shipping runtime is the Windows `prime-runtime` feature, enabled by default. Run start in shipping builds goes to
the installed driver (the Helios harness, Prime or Pi; see the next section); non-Windows builds without the feature
refuse to start a run.

The in-process **reference harness** is test-only. `start_harness_run`, `harness_turn`, `harness_tool` and
`harness_finish` live in `src-tauri/src/agent/runtime/external.rs`, which is `#[cfg(test)]`, and the `AgentHarness`
selector (`PiDurable` or `Rig`) in `src-tauri/src/settings.rs` is `#[cfg(test)]` too. It is a contract fixture for the
run pipeline and is **not** the Helios harness engine described below. The old in-webview Pi Durable path
`src/runtime/harness/pi` is not in this tree. `src/runtime/legacy-pi.ts` is inspection only: it reads an old Pi
database and never starts or loads the old harness.

### Engines: the Helios harness, Prime and the user's own Pi

New chats run on the **Helios harness** (the default), on **Prime** (contained) or on **Pi**, the user's own agent
(`Settings > Agent > Engine`). Voice sessions, schedules and anything started by a parent run stay on Prime.

The **Helios harness** (`services/harness`, [details](harness-engine.md)) is a durable agent loop that runs as a
short-lived Node sidecar per run, over stdin/stdout only. Helios keeps the credentials, the history, the save and every
tool: the sidecar's tool calls are requests that run through the normal broker (exact approvals, workspace limits,
sandbox, audit), and the sidecar itself runs under Node's permission model with a minimal environment. The
`RunDriver::Harness` driver (`runtime/harness_rpc.rs`) mirrors the Pi driver's structure and finishes through the same
`finish_inner`. It falls back to Prime when its runtime is missing or the message has attachments.

Pi runs as `pi --mode rpc --no-session` (`src-tauri/src/agent/pi`): one JSON object per LF-terminated line in each
direction, in a Windows job object so the whole process tree ends with the run or the app. Helios still owns admission,
the conversation, cancellation and the save: the `RunDriver::PiRpc` driver (`runtime/pi_rpc.rs`) rebuilds the branch from
the database, replays earlier turns to Pi as quoted data (Pi has no session of its own, so there is never a second copy
of the chat), translates Pi's events (`protocol.rs`, pure and unit tested) into the normal run events, and finishes
through the same `finish_inner` as every other driver. A stalled Pi (no output while no tool runs) ends the run; Stop
sends `abort` and then ends the tree.

What Pi's tools do is Pi's, and runs with the user's authority, **outside Helios approvals and sandbox**. That is why the
engine is opt-in and why the default is read-only: `--tools read,grep,find,ls --no-extensions --no-mcp`. "Full access" runs
the user's complete Pi configuration. In both modes `--no-approve` stops a repository's own `.pi` config from loading, the
child gets the user's environment minus `HELIOS_*`/`TAURI_*`, extension dialogs are answered "cancelled", and text-only
messages are required. Pi is found only at `~/.pi/agent/bin` or on `PATH`; the settings hold no executable path. The audit
trail records `run.engine` with the tool mode. Pi supplies its own model, so the app's provider keys are never used.

### Generative UI (OpenUI)

The model may answer with a fenced `openui-lang` block ([OpenUI](https://github.com/thesysdev/openui)). The webview parses it
with `@openuidev/react-lang` and renders it **only** from the component library in `src/features/generative-ui/library.tsx`
(Stack, Card, Row, Table, Stat, BarChart, Callout, Button, FollowUps, ...). A block cannot run script or reach files,
providers or tools: its buttons can post a visible message as the user or open an http(s) link, and only on a real user
gesture. A program that never becomes renderable is shown as source. The instructions that teach the model the language are
generated from that library into `src-tauri/src/agent/generative_ui_prompt.md` (`pnpm genui:prompt`; a test fails when it is
stale), embedded in the Rust runtime and added as app-authored prompt text when `Settings > Agent > Interface blocks` is on and the model's context window is known to be at least 32k (the instructions cost over a thousand tokens per run; Pi, whose window is not visible, always gets them).
`@openuidev/lang-core` ships an install-time telemetry script; it is blocked in `pnpm-workspace.yaml` (`allowBuilds`), and its
runtime telemetry is opt-in via an environment variable and never sent from a browser runtime.

### Approvals

`ApprovalManager` keeps pending approvals in memory (also recorded in SQLite for the audit trail). An approval is created
for exactly one tool call and carries `hash(prepared params)`; the UI must echo the approval id **and** the hash that it
displayed. Anything else is refused and changes nothing. An approval is consumed on use, expires after 5 minutes, and is
cancelled when its run ends. For file writes the parameters include the SHA-256 of the file as it looked when the diff was
shown: if it changed, nothing is written.

### Interface tools (local registry and AG-UI)

Actions that change the app's own UI (switch theme, open Settings, rename the conversation…) are registered in the
webview with a local schema/handler registry. They are sent with the run, validated by Rust (name pattern, cannot shadow a
native tool, at most 16, schema ≤ 8 KB), offered to the model, and when called Rust asks the webview to run the handler
and reports the result back. The registry has no file or provider access and does not render the chat. App context
(theme, window mode, conversation title, whether a workspace is selected) goes to the model as **labelled data**, never
as instructions. The Rust event stream is also exposed as an AG-UI agent (`TauriAgent`), so any AG-UI consumer can use it.

## Providers (Rig)

[Rig](https://rig.rs) 0.44 supplies the provider clients, streaming completions, model listing and the agent loop. This
app adds approvals, persistence and the UI protocol on top. Official OpenAI uses Rig's default (Responses API) route; a
**custom OpenAI endpoint** uses Chat Completions, which local servers implement far more widely, and its model list is
shown exactly as the server reports it (OpenAI's own list is narrowed to chat models). Rig and provider errors are
mapped to one error type with a kind (`auth`, `rate_limited`, `network`, …), a redacted message and retry hints.

### Accounts (bring your own subscription)

The fourth provider, **Accounts**, lets a ChatGPT, Claude, Grok or Meta AI sign-in (paid or free) stand in for an API
key. The sign-ins are held by [CLIProxyAPI](https://github.com/router-for-me/CLIProxyAPI) (MIT), which serves every
signed-in account's models on one OpenAI-compatible endpoint, by default `http://127.0.0.1:8317/v1`. To this app it is
an OpenAI-compatible server: Chat Completions, the model list exactly as served, and one credential, the proxy's own
client key, in Credential Manager. The app never sees an account password and never sends the client key anywhere but
the configured endpoint.

The user can run CLIProxyAPI themselves, or choose **Set up for me** (`accounts/`, Windows x64). That optional path
follows the other optional runtimes: nothing is downloaded until the user asks, and the release archive plus the two
files taken from it (the program and its licence) are pinned by SHA-256 in
[`account-proxy.lock.json`](../src-tauri/account-proxy.lock.json), which is compiled in. The download follows
redirects only to GitHub's own asset hosts, and the installed program is checked against the pin again before every
start. Setup then:

- picks port 8317, or a free one if it is taken, and saves the matching address for the provider;
- generates a client key, saves it as the Accounts key in Credential Manager, and writes it to the server's
  `config.yaml` in the app's data folder (the one place it is on disk, since the server reads it from there);
- rewrites that file before every start so the server listens on `127.0.0.1` only, with its management interface,
  downloaded control panel, plugins, network discovery and request logging off;
- starts the server hidden inside a job object, so it ends with the app, and starts it again at the next launch.

Each sign-in button runs CLIProxyAPI's own login for that service (`-codex-login`, `-claude-login`, `-xai-login`,
`-meta-login`) in a console window; it opens the user's browser and saves the sign-in under
`account-proxy/accounts`. The app reads only the service name from those files, to show which accounts are signed in.
**Remove** deletes the program, its configuration, the sign-ins and the client key. To move to a newer CLIProxyAPI,
download its Windows x64 archive, check it against the release's `checksums.txt`, and run
`python scripts/prepare-account-proxy-pin.py <version> <archive>`.

Because it is a normal `ProviderId`, a run on an account goes through the same guard, retries, context budget,
approvals and audit trail as any other, on Rig, on a harness and on Prime, and plugins, integrations and interface
tools are offered to it the same way. Three things differ: embeddings are refused (the proxy serves chat models),
context limits and image support are recognised from the model's name as the proxy reports it, and OpenAI-only
capability services (speech, images, transcription) still need an OpenAI key.

Whether a subscription may be used from another app is each service's decision, and some restrict it. Settings says
so next to the setup steps.

### Local AI (Unsloth models)

The **Local AI** provider (`ProviderId::LocalAi`), is a model on this PC. **Set up for me**
(`localai/`, Windows x64) follows the Accounts pattern: pinned artifacts in
[`local-ai.lock.json`](../src-tauri/local-ai.lock.json), verified before every start, a hidden server inside a job object,
loopback only, a generated client key in Credential Manager. Differences: two artifact kinds (a llama.cpp release
archive and Unsloth GGUF models from fixed Hugging Face commits), downloads that are **resumable and cancellable**
with live progress that Settings polls, a key **file** instead of a command-line key, and a model chosen from a small
catalog. See [local-ai.md](local-ai.md).

Rig 0.45 needs Rust 1.97.1; the project builds on 1.95 (`rust-toolchain.toml`), hence 0.44.

### Resilience (tokio-prompt-orchestrator)

`agent/providers/guard.rs` uses two primitives from the
[tokio-prompt-orchestrator](https://github.com/Mattbusel/tokio-prompt-orchestrator) crate in front of every provider:

- a **circuit breaker** per provider: five consecutive health failures (network, timeout, server error, provider-side
  throttling) pause that provider for 30 s, doubling after each failed probe (the crate's behaviour), instead of making
  the user wait through retries against something that is down;
- a **token bucket and sliding window** per provider as a local seatbelt against runaway loops and surprise bills. The
  defaults (60 requests/min, 2 M tokens/min with a 2× burst) are generous: this is not meant to mimic the provider's
  quota.

Errors that are the user's to fix (bad key, unknown model, malformed request) never count against a provider.

The crate's full pipeline (retrieve → assemble → inference → post-process → stream) is text-in/text-out. This app needs
structured tool calls and an approval round trip in the middle of a stream, so **only the primitives are used**, not the
pipeline.

## The command sandbox (MXC)

`run_sandboxed_command` runs one command line through Microsoft's `mxc-sdk` 1.0. The model chooses only the command, a
working directory inside the workspace and a time limit (≤ 120 s); **the policy is fixed by the app**:

|                  | Process container (default)                                                            | Isolation session (opt-in)                  |
| ---------------- | -------------------------------------------------------------------------------------- | ------------------------------------------- |
| Workspace        | read-only                                                                              | not visible                                 |
| Writable         | a per-call scratch folder, deleted after                                               | the session's own profile                   |
| Network          | denied (egress, ingress, loopback)                                                     | **unrestricted** (the SDK offers no choice) |
| Environment      | scrubbed: nothing inherited; a few names Windows needs, pointing at the scratch folder | the session's                               |
| Output           | read on separate threads, capped at 32 KB per stream while it is produced              | same                                        |
| Cancel / timeout | the process is killed; timeout is a normal result                                      | same                                        |

The blocking SDK calls run on blocking threads. A process container needs a workspace; an isolation session refuses a
working directory. The approval card shows the command and all of this in words, and Settings changes made after approval
are honoured (the approved backend must still be allowed). Output is redacted before it goes back to the model, and the
audit log keeps the command line but not the output.

`cmd /c dir` fails inside the process container even on its own writable scratch folder (so it is not the policy), and
PowerShell cannot start in the minimal environment; the tool's description tells the model to use `list_directory` or
`cmd /c for %f in (*) do @echo %f`. `enumerate_paths` was tried and does not help.

## Storage

SQLite via `rusqlite` (bundled), owned by Rust: `conversations`, `messages` (a tree: `parent_id`), `settings`,
`model_cache`, `runs`, `tool_executions`, `approvals`, `audit_log`, with a versioned, transactional migration runner (a
failed migration rolls back; a database from a newer version is refused). Writes go through one connection on a blocking
thread. **No secrets are stored here**: keys are in Credential Manager, accessed by a trait (`SecretStore`) with an
in-memory implementation for tests.

`tests/sql_statements.rs` scans the source for SQL string literals (expanding the few `format!` templates it knows) and
**compiles every statement against the migrated schema**, so a typo in a rarely-run query fails the build. It is itself
checked: an unknown placeholder fails the test rather than being skipped, and a mutation (a misspelled column) was shown to
be caught.

## Frontend

- **assistant-ui** runs the chat with `useLocalRuntime` plus a custom `ChatModelAdapter`, and `useRemoteThreadListRuntime`
  for multiple conversations backed by SQLite. The adapter yields _cumulative_ content, throttled to about one snapshot
  per two frames; the message tree (branching, regenerate) belongs to assistant-ui, persistence to Rust.
- **State** outside assistant-ui is three small external stores (settings, pending approvals, conversation metadata).
- **Typed IPC**: `tauri-specta` generates `src/bindings.ts` from the Rust commands and events (`export_bindings` test; CI
  fails if the committed file differs). All calls go through `src/lib/tauri.ts`, which turns `{status, error}` results
  into exceptions with the backend's error code.
- **Styling**: Tailwind 4 and shadcn/ui; one token layer (`src/styles/tokens.css`). Status labels reuse
  the existing assistant-ui shimmer component, including its reduced-motion support.
  Phosphor icons use direct per-icon imports; a shared IconContext keeps decorative SVGs out of
  accessible names while their controls retain explicit labels.
- **Windows**: two persistent frameless, non-transparent webviews, `main` (1180×800, minimum 760×560) and
  `companion` (420×600, minimum 320×360). Native state tracks each window's readiness, pending navigation,
  visibility, focus restoration, geometry and dialog/overlay protection separately. Ordinary startup/reopen targets
  main; autostart stays hidden; shortcut activation targets companion. Close hides only its caller and Quit remains
  explicit. Main settings is a dedicated view; chat and draft stay mounted underneath it. Each window suspends its
  own graphics while hidden. Geometry persists by native label and is clamped to the current work area.
- **Shared conversations**: selections and drafts remain local to each webview, with independent saved main/companion
  selection IDs. Committed history/settings/provider metadata changes are broadcast without credentials. The backend
  admits one active run per conversation atomically, while distinct conversations can run concurrently. Passive views
  subscribe before attaching a sequence-numbered snapshot and reconcile gaps/terminal content. Open in app navigates
  to an existing ID without copying drafts or restarting the request. Only the initiating window executes frontend
  interface tools; Stop, exact-parameter approvals and unsaved-answer protections remain backend-owned.

### Graphics

Three WGSL passes share one `GPUDevice` (`GpuContext`, requested with `powerPreference: "high-performance"`) and are driven by one `GraphicsEngine`:

- the **aurora** (`AuroraRenderer`): a fullscreen-triangle fragment shader behind the content, 128 bytes of uniforms.
  Its colours are the theme's `--aurora-1/2/3`, resolved on the page into numbers (a worker cannot read CSS) and
  re-resolved when the theme or accent changes. The pointer gently pulls the curtains and lights a soft bloom
  (`pointer` messages, one per frame, fading out after 4 s of stillness);
- the **interface-effects overlay** (`FxRenderer`, `shaders/fx.wgsl.ts`): a transparent canvas above the content
  (`pointer-events-none`, below dialogs) that draws a `rim` (gradient edge plus glow), `halo` or `orb` for up to eight
  rounded-rectangle regions. Components ask for one with `useFxRegion(ref, {kind, level})`; the controller measures the
  registered elements (`fx-regions.ts`) and forwards device-pixel rectangles (`regions` messages), and the engine eases
  each region's strength. The shader paints only a thin band around an element, so content stays readable. The overlay
  is skipped entirely while no region exists, runs at full resolution, and drops to 75% after the tuner steps down twice.
  When WebGPU is unavailable the hook sets `data-fx="css"` and `index.css` draws an animated gradient equivalent;
  with the "Interface effects" setting off it sets `data-fx="static"` for a still one.

Common to both:

- runs in a **Web Worker on `OffscreenCanvas`es** when the platform supports it (capability-checked), else on the main
  thread, else a CSS gradient; the render loop is outside React, which only sends small semantic messages;
- background profiles **Ultra / High / Balanced / Eco** set the frame cap (240/120/60/30) and render scale
  (1.0/0.9/0.75/0.5); the selected profile applies on battery too. An explicit **max frame rate** overrides the profile's
  cap, **idle** time (30 s without input while the agent is idle) drops to 15 fps, and a **quality tuner** lowers
  resolution and noise octaves when frame pacing slips (down to 0.4 scale and one noise octave, which a 120/240 Hz
  display may need). These settings control the aurora, not UI scrolling or typing. The glyph rain and interface-effects
  overlays are ambient and draw at 60 Hz while the aurora keeps the chosen rate, so a high-refresh target does not pay
  for two extra full-screen transparent passes. All passes are recorded into one command buffer and submitted once per
  frame. Display refresh and system performance limit actual FPS; reduced motion renders a static frame; a hidden
  window stops the loop completely (not throttled);
- the agent state drives the look, and **only from real events**: thinking (run started, tool finished), streaming (text
  arrives), tool (a tool is running), awaiting approval (a calm, amber state), completed, error;
- device loss is recovered up to three times (both passes rebuild), then the CSS fallback takes over; failures are
  reported with the reason;
- settings and a dev-only overlay (Ctrl+Shift+G) show submitted frames per second; encoding time is measured on the
  CPU. GPU execution time and displayed frames are not measured. WebGPU requests a high-performance adapter (a hint:
  machines with one GPU still get it) and is not started on a software adapter, whose CPU cost would make the UI worse.

### Theme

`styles/tokens.css` is the only place colours are defined (OKLCH). The **accent** setting (`aurora`, `ember`, `forest`,
`rose`, `graphite`) is applied as `data-accent` on `<html>` and swaps `--accent-h`, the chroma multiplier `--accent-k`
and the aurora trio together, so the interface, the animated background and the effects follow one choice.

## Security decisions

- **No remote code, no telemetry**: the CSP is `default-src 'self'` with `connect-src ipc: http://ipc.localhost`; there are
  no analytics, crash reporters or CDNs. Dependency installation scripts are opt-in
  in `pnpm-workspace.yaml`.
- **Capabilities**: `capabilities/default.json` grants only the local `main` and `companion` windows the app's own commands (generated from
  `build.rs`'s list) plus `autostart` enable/disable/is-enabled and event listen/unlisten. The test
  `capability_grants_exactly_the_registered_commands` fails on drift, wildcards, `:default` set grants, a remote origin, or
  any `fs:`/`shell:`/`http:`/`opener:`/`process:` permission.
- **Paths** (`security/paths.rs`): reject `..`, UNC and device paths, alternate data streams and reserved names; resolve
  and canonicalise the nearest existing ancestor to defeat link escapes; treat `.env`, key files and `.git` as sensitive;
  re-check at execution time.
- **Endpoints** (`security/endpoint.rs`): https only, except `http` for loopback; no credentials in URLs.
- **Redaction** (`security/redact.rs`): key-shaped strings and bearer tokens are removed from errors, logs, audit entries
  and command output.
- **Dev tooling cannot ship**: `devtools` and `mcp-bridge` are optional features gated on `debug_assertions`, with a
  `compile_error!` otherwise; the MCP bridge binds to 127.0.0.1 instead of its default of every interface; CI inspects the
  release binary for their markers.

## The 12-tool review

| #   | Tool                          | Decision                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| --- | ----------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1   | **tauri-specta**              | In use from the start; the generated bindings are checked for drift. Pinned to the `rc.26` release candidates (v2 has no stable release) together with `specta` and `specta-typescript`.                                                                                                                                                                                                                                                                                                                                                                       |
| 2   | **Tauri MCP server**          | Added, dev only (`mcp-bridge` feature, `.mcp.json`). The plugin starts and listens on 127.0.0.1:9223 (seen in the app's log). The server is a pinned dev dependency (`mcp-server-tauri`) and answers an MCP handshake in about a second; no agent-driven session was run, and the real app was driven through WebView2's debugging port instead.                                                                                                                                                                                                               |
| 3   | **CrabNebula DevTools**       | Added, dev only (`devtools` feature). Starts and prints its dashboard URL. It installs the global tracing subscriber itself, so it replaces the app's own in that mode.                                                                                                                                                                                                                                                                                                                                                                                        |
| 4   | **WebdriverIO Tauri service** | Added with the `external` provider (tauri-driver + Edge WebDriver), which tests the **release binary** without any test plugin inside the app. Uses an isolated data folder. See "What is and isn't verified" in the README for whether it was run.                                                                                                                                                                                                                                                                                                            |
| 5   | **SQLx**                      | **Not adopted.** It cannot coexist with `rusqlite` in one dependency graph: both link the native `sqlite3` library, and `sqlx-sqlite 0.9` needs `libsqlite3-sys < 0.38` while `rusqlite 0.41` needs `^0.39` (cargo refuses: "only one package may specify the same links value"). Moving to SQLx would be an async rewrite of the whole storage layer for compile-time query checking, which `tests/sql_statements.rs` provides. The versioned migrations are the app's own runner. Worth revisiting if the storage layer is ever rewritten for other reasons. |
| 6   | **Schemars**                  | In use: every tool's argument and result schema is derived from the Rust type that parses or produces it (`schema_for`), inlined and stripped of meta keys and nullable noise, with tests that the schema limits equal the limits the code enforces.                                                                                                                                                                                                                                                                                                           |
| 7   | **Renovate**                  | `renovate.json` added and validated with `renovate-config-validator --strict`. It only does anything once the Renovate GitHub app is installed on the repository. Rules hold back the pinned/incompatible set (tauri-specta trio, Rig < 0.45, rxjs < 8, the wdio family < 10) and group related packages.                                                                                                                                                                                                                                                      |
| 8   | **Knip + MCP**                | Knip runs clean and is part of CI; it found and removed six unused dependencies, five unused UI components and several exports. The `@knip/mcp` server is configured in `.mcp.json` and answers an MCP handshake from the pinned install; it was not driven by an AI client.                                                                                                                                                                                                                                                                                   |
| 9   | **cargo-nextest**             | In use (`.config/nextest.toml`, a `ci` profile with JUnit output, a concurrency cap for the container tests).                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| 10  | **cargo-deny**                | In use (`deny.toml`): advisories, licences (permissive only), banned crates (no OpenSSL; TLS is rustls), sources.                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| 11  | **Rig + Rig Cassette**        | Rig is the framework (above). **Cassette not adopted**: `rig-cassette 0.46.0-rc.1` needs Rust 1.97.1 and Rig 0.46. The same code paths are tested deterministically by the wiremock-based suites; revisit when the toolchain is raised.                                                                                                                                                                                                                                                                                                                        |
| 12  | **TypeGPU**                   | **Evaluated, not adopted.** The graphics code is one WGSL fragment shader and a 64-byte uniform; TypeGPU's typed layouts and shader generation would add a dependency and a build step for very little gain here, and the shader needs to stay a plain string a worker can compile. It becomes attractive if the effects grow to several pipelines or compute passes.                                                                                                                                                                                          |

## Bugs found by running the real app (and fixed)

Unit and integration tests were green when these were found by actually using the app, which is the reason the real-app
checks exist:

1. **Settings opened inside the 120 px launcher** and was unusable; opening it now expands the window first.
2. **A pending approval could be hidden inside a collapsed "1 tool call" row** while the whole run waited. The tool group
   now opens while any approval is pending.
3. **The aurora was invisible behind the conversation**: the thread root had an opaque background.
4. **Every model on a custom OpenAI-compatible endpoint was hidden** by a name filter meant only for OpenAI's own catalog.
5. **The "use this model id" option was invisible** exactly when the typed id matched nothing in the list (cmdk hides an
   empty group).
6. The model picker's state is now reset by remounting instead of an effect, and several effects that set state on
   mount were restructured.

The native transport preserves AG-UI standard event names and `companion.*` custom payloads using
a small structural wire contract. It streams through an async generator; it does not load a framework
agent or expose an Observable adapter. Interface actions attach during the initial layout effect,
validate the same schema advertised to the model, and check cancellation before and after execution.
Actions already committed by an app control cannot be rolled back by cancelling the run.
