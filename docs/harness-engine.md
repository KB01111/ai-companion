# The Helios agent harness engine

The **Helios harness** ([`services/harness`](../services/harness), built on Pi Durable) is the main agent engine for chats in the app. It owns the agent loop: planning, bounded read-only helpers, tool discovery, context pruning and compaction, and answer shaping. Helios keeps everything that needs trust.

This page is the integration contract. The harness's own features and configuration are documented in [`services/harness/README.md`](../services/harness/README.md).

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

- the harness runtime is not installed or Node.js is older than 22.19 (the Settings page says so; this is also logged);
- the message has attachments (the harness is text-only);
- the chat is a voice session, a scheduled run, or started by another run (subagents).

Choosing **Prime** or **Pi** in Settings changes the engine for new chats. An install that saved an engine choice keeps it; every other install gets the harness as its default.

## Packaging

| Build              | Where the runtime comes from                                                                                                                                                                                                                                        |
| ------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `pnpm tauri dev`   | the checkout (`services/harness/dist`, built on demand) and the Node.js on `PATH`                                                                                                                                                                                   |
| `pnpm tauri build` | `scripts/harness-build.mjs` stages `src-tauri/target/harness-runtime` (built sidecar, locked production dependencies installed with `npm ci --omit=dev --ignore-scripts`, skills, and the Node.js that built the app) and ships it as `<resources>/harness-runtime` |

`pnpm harness:build` builds the sidecar, `pnpm harness:stage` produces the staged runtime, and `pnpm test:harness` runs the harness's own test suite (CI runs it with the typecheck, the eval regression gate and the build).

The staged runtime is about 225 MB (Node.js 87 MB, production dependencies 135 MB, harness code 2 MB). The shipped Node.js is the one that builds the installer; it is not yet pinned by hash the way the Prime runtime is.

## Protocol

Defined in [`services/harness/src/embedded/protocol.ts`](../services/harness/src/embedded/protocol.ts) and mirrored in `src-tauri/src/agent/harness/protocol.rs`. Version 1; both sides validate everything they read, lines are LF-framed with a 4 MiB cap, and the key is rejected if it ever appears on the wire.

| Direction      | Message                                                                                                                                                            |
| -------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| host → sidecar | `run` (request, instructions, turn cap, provider route, tools), `tool_result`, `abort`                                                                             |
| sidecar → host | `ready`, `text`, `tool_start`/`tool_end` (harness-internal tools such as the plan), `host_tool` (a request to run one of Helios's tools), `usage`, `done`, `error` |

## Not done yet

- **Desktop acceptance.** The Rust engine compiles and its pure parts are unit tested, and the sidecar is tested end to end against a local OpenAI-compatible endpoint, but a full desktop run (installed build, real provider, approvals in the UI) has not been qualified. Treat the default as unverified until it passes the same gates as Prime in [release qualification](release-qualification.md).
- **Attachments and vision** go to Prime.
- **Per-conversation model settings** (reasoning effort, temperature) are not passed to the harness yet; its model uses the provider's defaults plus the context window and output limit Helios knows.
- **Plan mode** and **durable resume** across app restarts are not used: Helios owns the saved conversation and never replays interrupted actions.
- **Runtime size and pinning:** the staged runtime could be pruned or bundled, and its Node.js should be pinned by hash.
