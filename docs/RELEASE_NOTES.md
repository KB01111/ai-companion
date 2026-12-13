# Helios AI 0.3.8

- **Helios agent harness (default engine):** new chats run on the bundled **Helios harness** (`services/harness`, built on Pi Durable) for planning, bounded read-only helpers, tool discovery, and context compaction while every tool execution still runs inside Helios behind exact approvals and sandbox limits. Switch between **Helios harness** (default), **Prime** (contained), and your own **Pi** agent (`pi --mode rpc`, opt-in and read-only by default outside Helios approvals) in **Settings → Agent → Engine**. Attachments, vision, voice, and scheduled work stay on Prime. See [the harness engine](harness-engine.md) and [architecture](architecture.md#engines-the-helios-harness-prime-and-the-users-own-pi).
- **Settings → Providers → Local AI:** one click downloads a pinned `llama.cpp` server and an [Unsloth](https://unsloth.ai) GGUF model (default Qwen3 4B Instruct, 2.5 GB), verifies both against built-in SHA-256 digests, and runs them locally on this PC only. Downloads show progress and can be cancelled and resumed; models can be added, switched, and deleted; GPU offloading can be disabled. Optional and off until chosen. See [Local AI](local-ai.md).
- **Interface blocks** ([OpenUI](https://github.com/thesysdev/openui)): the model can answer with tables, figures, bar charts, callouts, and clickable choices rendered from a fixed component library that cannot run code. Taught only to models with a known context window of at least 32k; toggle in **Settings → Agent**.
- **Settings → Knowledge:** choose an embedding model, add files or notes to a local vector index (with optional Qdrant Cloud sync), and let the assistant search them in Personal chats. Off until switched on. See [knowledge base](knowledge-base.md).
- **Copilot key & private signed updates:** signed identity-enabled installers register Helios AI in Windows' Copilot-key picker while Windows retains control of the user's selected app. Normal builds enable in-app checks and confirmed installation of signature-verified updates from **Settings → About** through the private update gateway (`/updates/latest.json`) after owner Google sign-in and release configuration are provisioned. See [private Google updates](private-google-updates.md).
- **Visuals & high-refresh WebGPU pipeline:** Midnight is the default accent (with Aurora, Ember, Forest, Rose, and Graphite also available), featuring ray-traced drifting bubbles, tool-reactive background effects, a transparent GPU interface overlay (**Settings → Appearance → Interface effects**), high-performance GPU adapter selection, single-command-buffer rendering, 60 Hz ambient overlays, and automatic quality step-down for 120/240 Hz displays. Existing installs that used Aurora move to Midnight once while later choices persist; reduced motion and CSS fallbacks remain supported.
- **Workspace & settings polish:** all 11 settings sections are reachable from the workspace settings view, saved themes and accents apply before first paint, background polling pauses while windows are hidden, and Rust backend mutexes and startup profile validation fail safely without process aborts.

Local signing uses a self-signed development certificate for Kevin Bridgelal. This does not establish public certificate trust or installed Copilot-key/update acceptance. See [Copilot key and signed updates](copilot-key.md).

## Helios AI 0.2.1 — private preview patch

- Quality selections now apply on battery, including low battery. Ultra, High, Balanced and Eco retain their selected frame-rate target and render resolution instead of silently falling back to Balanced or Eco.
- Appearance settings identify these as background quality controls and show measured background FPS, with paused and reduced-motion states. They do not change scrolling or typing frame rates. Display refresh and system performance still limit actual FPS.
- Regression coverage checks every quality button on battery and verifies frame-rate and resolution changes without restarting the renderer.

This patch remains an unsigned private evaluation prerelease, with manual installation and no configured signed updater. Higher background profiles can increase battery use. The qualification limits below still apply; live hardware FPS and installed upgrade acceptance have not been verified for this patch.

## Helios AI 0.2.0 — development candidate

Helios AI combines a full Windows desktop workspace and separate Alt+Space companion. The existing artwork/layout is retained with dark blue interactive accents. Independent chats and drafts share durable history, settings, active-run observations and exact approval decisions.

This candidate adds Rig-backed OpenAI/Anthropic/OpenRouter/local chat; separately configured Tavily and OpenAI capabilities; owned attachments, PDF/document/OCR observations and explicit vision; dictation, agent voice and Realtime read-aloud; immutable image generation/editing; projects, presets, knowledge, approval-gated memories and temporary chats; MCP connectors with scoped vault credentials/OAuth PKCE; durable local schedules with inspectable approvals and one catch-up; and opt-in managed-browser/scoped Windows UI Automation actions.

Automation is explicitly targeted, typed, one-use approval-gated, cancellable and reobserved. Optional Chrome for Testing is pinned/checksummed and uses a fresh owned profile with sandboxing and denied downloads. Host windows bind process creation/window/runtime-element identity. Protected authentication, password, payment, security and Helios authority surfaces are refused. Screenshots remain local; generic CDP/JavaScript and ungranted existing browser sessions are unavailable. The policy intentionally supports a conservative subset of pages and native controls. See [usage and boundaries](../README.md#controlled-automation-boundaries).

Data/vault/updater compatibility and the original MSI UpgradeCode are preserved. Restored backups clear existing authority, disable MCP and pause schedules; automation grants are never persisted. The helper shares the app's signing identity only when an owner-signed build exists. No signing or installed acceptance is claimed here.

The optional Python runtime uses rebuilt Windows extensions to load pandas, Matplotlib and Pillow in the strict native sandbox. The local qualification generated all eight required output formats. Existing users can install the new runtime and check compatibility from Analysis.

Public release still requires owner-provided Authenticode and updater keys, signed installation, upgrade and rollback, hosted CI and acceptance of the configured providers, MCP, OAuth and native desktop integrations. See [historical verification](verification-2026-11-04.md) and [release qualification](release-qualification.md).

No telemetry, analytics, hosted accounts, sync, billing or automatic remote uploads. Source commits, prepared packages and fixture passes do not authorize release publication or merging.
