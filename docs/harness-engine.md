# The Helios agent harness engine

The **Helios harness** ([`services/harness`](../services/harness), built on Pi Durable) is the main agent engine for chats in the app. It owns the agent loop: planning, bounded read-only helpers, tool discovery, context pruning and compaction, and answer shaping. Helios keeps everything that needs trust.

This page is the integration contract. The harness's own features and configuration are documented in [`services/harness/README.md`](../services/harness/README.md).

## Source

`services/harness` is based on [KB01111/helios-piharness](https://github.com/KB01111/helios-piharness) at `b686604`, with Pi Durable 1.8. The desktop runtime adds:

- `src/sidecar.ts`, `src/embedded/` (the stdin/stdout protocol, session and host-tool bridge) and `tests/embedded-session.test.ts`;
- `src/runtime/custom-provider.ts` (one host-chosen, host-authenticated model endpoint);
- hooks in `src/index.ts`, `src/contracts/harness-port.ts`, `src/harness/conversation-svc.ts` and `src/tools/subagent.tools.ts` for host tool packs, the selected provider, thinking level, and redacted failure details. The sidecar limits delegation to bounded researcher and reviewer profiles and uses the app's tool broker for actions. Standalone tool packs and detached subagents stay outside the desktop session.

To sync, copy upstream over `services/harness` keeping those files and hooks, then run `pnpm harness:embed-patch <new-upstream-commit>` with the full 40-character commit. It rewrites `src-tauri/harness-embed/helios-embed.patch` (the hooks above, as a patch against that commit), records the commit in `src-tauri/harness-embed/upstream-commit.txt` and writes the digests to `src-tauri/harness-embed/checksums.json`. Pass the commit: otherwise the patch is made against the old base and will not apply to the newest upstream. Then run `pnpm test:harness`, `npm --prefix services/harness run typecheck` and `npm --prefix services/harness run eval`. A Rust test fails when the patch or a vendored hook changes without the patch being regenerated.

## Latest from GitHub, in one click

[KB01111/helios-piharness](https://github.com/KB01111/helios-piharness) is the main agent harness, and the app can replace its shipped copy with the newest commit of the repository's default branch. **Settings → Agent → Engine → Helios harness** shows the commit in use, the newest commit on GitHub, and one button (**Download and build the latest**, **Update to the latest**, or **Rebuild**). Nothing else has to be installed.

What the button does (`src-tauri/src/agent/harness/update.rs`):

1. Resolves the newest commit (`api.github.com`) and downloads its source archive (`codeload.github.com`). Only these fixed hosts are contacted, over HTTPS, without following redirects, with size limits.
2. Unpacks it, refusing links, special files, path escapes and oversized trees, then adds the Helios embedding layer: the sidecar sources (`src/sidecar.ts`, `src/embedded/`, `src/runtime/custom-provider.ts`, compiled into the app from `services/harness`) and `helios-embed.patch`. An upstream that already carries `src/sidecar.ts` is used as it is. If upstream changed the hooked files so the patch no longer fits, the install stops with that reason and the shipped harness stays in use.
3. Builds with `npm ci --ignore-scripts` and `npm run build`. It uses the Node.js on `PATH` (22.19 or newer, with npm) or, on Windows, a Node.js downloaded once into `harness-runtime/node` and checked against a pinned SHA-256 (`NODE_VERSION` in `update.rs`).
4. Stages the runtime like `scripts/harness-build.mjs` (production dependencies only, `node.exe`, a manifest of every file with size and SHA-256).
5. Starts the staged sidecar once under the same Node permission restrictions as a real run and requires its `ready` line at this app's protocol version.
6. Switches `harness-runtime/current.json` over to the new build. Everything before this step happens in a work folder, so a failure, a protocol mismatch or **Cancel** leaves the previous harness untouched. The previous build stays on disk until the next launch, because a chat may still be running from it.

A downloaded runtime lives in `<app data>/harness-runtime/<commit>/` and is verified before it ever starts: the tree must match its manifest exactly (nothing added, missing, linked or resized), and every file's hash must match, with the dependencies hashed in the background just like the bundled runtime's. The manifest digest comes from `current.json`, so this guards against a damaged, partial or modified install; it does not defend against software that can already write to the app data folder as the user. A downloaded runtime that fails its check is not started; chats use the shipped one until **Download and build the latest** rebuilds it. Every check of an installed runtime reads the files again, and a rebuild is checked afresh before it is used.

The downloaded harness wins over the shipped one while it is present and intact. The dependencies of the downloaded commit come from npm exactly as its `package-lock.json` pins them.

Commands (all in `commands/app.rs`): `check_harness_update` (newest vs. installed commit), `install_harness_runtime(force)` (starts the background install), `get_harness_install_state` (phase, message, error; polled by the page) and `cancel_harness_install`.

## What runs where

```
 Helios AI (Rust)                                        harness sidecar (Node, one per run)
┌───────────────────────────────────────┐   stdin     ┌─────────────────────────────────────┐
│ admission · history · cancellation    │ ──────────▶ │ run request · tool results · abort  │
│ providers' keys (Credential Manager)  │   stdout    │ agent loop (Pi Durable)             │
│ tool broker: prepare → approve →      │ ◀────────── │ text · tool requests · usage · done │
│   execute · sandbox · audit           │             │ calls the selected model endpoint   │
└───────────────────────────────────────┘             └─────────────────────────────────────┘
```

- **No listening socket.** The sidecar speaks JSON lines over stdin/stdout to the one process that started it. Nothing else on the machine can reach it.
- **Tools run in Helios.** The harness is offered Helios's tools for the run (workspace files, sandboxed commands, MCP integrations, memories, image tools, interface tools), respecting the preset's allowed tools and the user's disabled tools. A call from the harness is a _request_: Rust prepares and validates the arguments, asks for the exact approval when the tool is gated, executes inside the workspace limits and sandbox, records the result and returns the recorded text. The sidecar can't run a tool itself.
- **The sidecar can't touch the machine.** It starts under Node's permission model (`--permission`): it may read only its own runtime directory and a per-run scratch directory, may write only the scratch directory, and can't start processes or workers. It starts with an empty environment plus the few variables it needs, a 768 MB heap limit, and inside the same Windows job object as the Pi engine, so the whole tree ends with the run or the app.
- **The model key is handed over once.** Rust reads the key of the conversation's selected provider from Credential Manager and passes it in the child's environment. It is never in arguments or on the wire, the sidecar removes it from its own environment before any tool or library can read it, and it is only ever sent to the endpoint configured for that provider. A custom destination never receives another service's key.
- **History and persistence stay in Helios.** The sidecar gets the new request plus earlier turns as quoted data (like the Pi engine). It keeps no conversation of its own: its databases are in memory and its scratch directory is deleted when the run ends. The harness's autonomous long-term memory, background consolidation, self-improvement loop, code-mode sandbox and answer verifier are off in this mode; the app's own approval-gated memory remains the only memory.

## Providers

The sidecar talks to the same provider, endpoint and model Helios selected for the conversation:

| Helios provider                                                                          | API used by the harness              |
| ---------------------------------------------------------------------------------------- | ------------------------------------ |
| OpenAI (official endpoint)                                                               | Responses                            |
| OpenAI with a custom endpoint, OpenRouter, OpenCode Go, Command Code, Accounts, Local AI | Chat Completions (OpenAI-compatible) |
| Anthropic                                                                                | Messages                             |

## When Prime answers instead

The harness is the default engine (**Settings → Agent → Engine**). A chat runs on Prime, the more contained engine, when:

- the harness runtime is not installed (neither downloaded nor shipped) or Node.js is older than 22.19 (the Settings page says so; this is also logged);
- the message has attachments (the harness is text-only);
- the Coding conversation has a repository selected, so edits run in its private checkout;
- the chat is a voice session, a scheduled run, or started by another run (subagents).

Choosing **Prime** or **Pi** in Settings changes the default engine for new chats. An install that saved an engine choice keeps it; every other install gets the harness as its default.

## Packaging

| Build              | Where the runtime comes from                                                                                                                                                                                                                                        |
| ------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| a download         | **Settings → Agent** builds the latest GitHub commit into `<app data>/harness-runtime/<commit>` (see [Latest from GitHub](#latest-from-github-in-one-click)); it takes precedence over the shipped runtime below                                                    |
| `pnpm tauri dev`   | the checkout (`services/harness/dist`, built on demand) and the Node.js on `PATH`                                                                                                                                                                                   |
| `pnpm tauri build` | `scripts/harness-build.mjs` stages `src-tauri/target/harness-runtime` (built sidecar, locked production dependencies installed with `npm ci --omit=dev --ignore-scripts`, skills, and the Node.js that built the app) and ships it as `<resources>/harness-runtime` |

`pnpm harness:build` builds the sidecar, `pnpm harness:stage` produces the staged runtime, and `pnpm test:harness` runs the harness's own test suite (CI runs it with the typecheck, the eval regression gate and the build).

The staged runtime is about 216 MB in roughly 14,000 files (Node.js 87 MB, production dependencies about 125 MB, harness code 2 MB). The shipped Node.js is the one that builds the installer.

### Integrity of the shipped runtime

The installed runtime is pinned to the build that shipped it, the same way the other bundled runtimes are pinned by their lock files:

- **Staging** drops dot-named npm metadata (not needed at run time), refuses symbolic links, and writes `runtime-manifest.json`, which lists every file with its size and SHA-256. `pnpm tauri build` passes the manifest's own SHA-256 to the compiler as `HELIOS_HARNESS_RUNTIME_SHA256`, so it is part of the app binary.
- **Before the runtime first starts** (and before even `node --version` runs from it), Helios checks that the manifest is exactly that file, that the folder holds exactly the listed files (nothing missing, nothing added, such as a library placed next to `node.exe`, no links), that every size matches, and that Node.js, the sidecar, the skills and the package files hash correctly. This takes well under a second, starts in the background at launch, and runs once per process.
- **The dependencies' contents** are hashed in the background after launch. On a fresh install, Windows Defender scans each file the first time it is read, which takes about 45 seconds for the whole folder, too long to wait for before the first chat. A mismatch found there stops every later harness run.
- Any failure is logged and shown in **Settings → Agent** ("damaged or was changed … reinstall Helios AI"), and chats go to Prime. A release build without the compiled-in identity never starts an installed runtime. Development builds run the checkout's runtime unchecked.

This guards against a damaged, partial or modified install. It does not defend against software that can already write to the app's install folder as the user, which could change the app binary just as easily.

Each run's scratch directory (`%TEMP%\helios-harness\<run id>`) is removed when the run ends. Directories left by runs that never ended (the app was killed mid-run) are removed at a later start once they are three days old. Other profiles of the app may share the temporary folder, so newer ones are kept.

## Protocol

Defined in [`services/harness/src/embedded/protocol.ts`](../services/harness/src/embedded/protocol.ts) and mirrored in `src-tauri/src/agent/harness/protocol.rs`. Version 1; both sides validate everything they read, lines are LF-framed with a 4 MiB cap, and the key is rejected if it ever appears on the wire.

| Direction      | Message                                                                                                                                                            |
| -------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| host → sidecar | `run` (request, instructions, turn cap, provider route, tools), `tool_result`, `abort`                                                                             |
| sidecar → host | `ready`, `text`, `tool_start`/`tool_end` (harness-internal tools such as the plan), `host_tool` (a request to run one of Helios's tools), `usage`, `done`, `error` |

## Not done yet

- **Desktop acceptance.** `pnpm e2e:harness` runs the release build (`pnpm tauri build` first) in an owned profile and credential namespace, against a scripted local OpenAI-compatible model, and drives the real UI over the WebView2 DevTools protocol. It checks that:
  - the harness is the default engine and the shipped runtime passes its integrity check;
  - the model's request to read a sensitive workspace file waits at Helios's exact approval (also while the user takes time to decide);
  - a rejection reaches the model, and the file never leaves the machine;
  - a streamed answer renders, Stop disconnects a stalled provider stream and keeps its partial text, and every run is audited as `harness`.

  Run `pnpm e2e:harness --download-latest` to exercise the in-app GitHub and npm installer first and repeat the same checks against the downloaded build. The test records the active GitHub commit and removes the downloaded runtime with its isolated profile. This mode needs network access to GitHub and npm.

  It passed on 2026-11-29, including three soak runs that held the approval for 150 seconds (`HELIOS_AI_E2E_APPROVAL_HOLD_MS=150000`). It found that the first chat after a fresh build could exceed the old 15-second sidecar startup limit while Defender scanned the runtime (now 60 seconds, and startup failures include the sidecar's own error output).

  The test keeps its window minimized and records every input the window receives. It fails as inconclusive if any trusted (real) input arrives: during development, a person clicking the test window approved the pending read. That was correct behaviour (the read waited for, and honoured, an explicit Approve), but it was not the test's decision.

  `pnpm e2e:harness:live` does the same with real hosted models. Keys come from `HELIOS_AI_E2E_LIVE_OPENAI_KEY` and/or `HELIOS_AI_E2E_LIVE_OPENROUTER_KEY`, and are saved only in the session's own credential namespace, which is deleted afterwards. It checks a streamed answer per provider, then asks the model to read the sensitive file and checks that the model's own request is held for approval and that the rejected read never runs. It passed on 2026-11-29 with OpenAI `gpt-5-mini` (Responses) and OpenRouter `openai/gpt-4.1-mini` (Chat Completions).

  A conversation without a maximum output lets the harness ask for its default of 16,384 tokens. OpenRouter refuses that with `402` when the account's credit cannot cover it, and the error is shown in the chat. Set a maximum output in the model settings for such accounts.

  **Install, upgrade and rollback** passed on 2026-11-30 on a Windows 11 machine with an earlier 0.3.8 build installed:
  - the NSIS installer installed silently over it (no app started by the installer);
  - `pnpm e2e:harness` passed 12/12 against the _installed_ app (`HELIOS_AI_E2E_APPLICATION`), whose runtime check runs against the compiled-in digest;
  - the new build opened a temporary copy of the existing profile, migrated it (schema 21 to 22) and listed every conversation;
  - restoring the backed-up install folder and uninstall key returned all 1,871 original files byte for byte, and the old build started again.

  The desktop suites `pnpm e2e` and `pnpm e2e:prime` pass too; they need PowerShell 7 and `tauri-driver`. The Prime suite's profile opts into Prime, because the harness is the default engine.

- **Attachments and vision** go to Prime.
- **Plan mode** and **durable resume** across app restarts are not used: Helios owns the saved conversation and never replays interrupted actions.
- **Runtime size:** the staged runtime excludes optional dependencies (`--omit=optional`). Its files are pinned to the build (see [integrity](#integrity-of-the-shipped-runtime)), but the Node.js version is whatever builds the installer rather than a fixed, separately downloaded release. A harness built in the app uses the Node.js that built it (the user's own, or the pinned download).
- **In-app build acceptance:** the install pipeline is unit tested (patching, unpacking, manifest, activation, rollback). It was exercised end to end on a Windows machine against the repository's `4faab6e`; run it again from Settings after a protocol change.
