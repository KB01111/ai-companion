# OpenCode Go and Command Code Providers Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add OpenCode Go and Command Code as independent API-key chat providers, including model discovery, provider-specific request routing, and Settings UI.

**Architecture:** Extend the existing `ProviderId` and `ProviderHandle` flow rather than adding a separate provider subsystem. OpenCode Go uses its Chat Completions endpoint plus a stable conversation session header and its distinct model catalog route. Command Code uses the existing OpenAI-compatible route for OpenAI/open models, Anthropic Messages for Claude, and catalog metadata to hide non-chat entries.

**Tech Stack:** Rust 1.95, Rig 0.44, Tauri and Specta IPC bindings, React, TypeScript.

## Global Constraints

- Serialize provider IDs exactly as `opencodego` and `commandcode` (the enum's `lowercase` rename).
- Store each key in Windows Credential Manager under `provider:<provider-id>:api-key`; never place keys in SQLite, settings, or logs.
- OpenCode Go default base: `https://opencode.ai/zen/go/v1`; its catalog is served at the same base plus `/models`.
- Add `x-opencode-session: ses_<conversation-id>` to every OpenCode Go chat request, using the same value for all turns in a conversation. (Planned; not part of this PR.)
- Command Code base URL: `https://api.commandcode.ai/provider/v1`; filter with `supported_endpoints`, use Chat Completions for OpenAI/open models, and Anthropic Messages for Claude.
- Keep these providers chat-only; rejecting embedding requests for both is part of the planned follow-up.
- Do not add test files or run test commands unless the user explicitly requests tests or verification.

---

## File Map

- `src-tauri/src/agent/providers/mod.rs`: provider IDs, labels, defaults, Rig client setup, model catalog parsing, verification, completion routing, and chat-only embedding guard.
- `src-tauri/src/agent/runtime/mod.rs`: pass the current conversation ID into provider construction so OpenCode Go can reuse a stable session.
- `src/features/settings/ProviderSettings.tsx`: provider-specific API key help.
- `src/features/settings/providers-store.ts`: provider selector order.
- `src/bindings.ts`: generated `ProviderId` union, kept in sync with the Rust serialization names.
- `docs/architecture.md`: provider catalog, endpoint, and session behavior.

---

### Task 1: Register both provider identities and Settings entries

**Files:**

- Modify: `src-tauri/src/agent/providers/mod.rs`
- Modify: `src/features/settings/ProviderSettings.tsx`
- Modify: `src/features/settings/providers-store.ts`
- Modify: `src/bindings.ts`

**Interfaces:**

- Produces Rust `ProviderId::OpenCodeGo` serialized as `opencodego`, and `ProviderId::CommandCode` serialized as `commandcode`.
- Adds both IDs to `ProviderId::ALL`, with labels `OpenCode Go` and `Command Code`.
- Uses defaults `https://opencode.ai/zen/go/v1` and `https://api.commandcode.ai/provider/v1`; both catalogs live at `<base>/models`.
- Adds both IDs to the frontend `ProviderId` union, provider help map, and `PROVIDER_ORDER`.

- [x] Rely on the enum's existing `lowercase` rename so the wire names match the other provider IDs.
- [x] Update `as_str`, `label`, `default_endpoint`, and `ProviderId::ALL` together so persistence, Credential Manager names, model cache keys, and Settings all use the same IDs.
- [x] Add help strings that identify each service's own API key and state that its models are discovered after connection testing.
- [x] Discover both catalogs from the provider's base URL plus `/models`.
- [x] Insert both providers in `PROVIDER_ORDER` and update the generated TypeScript union with the exact Rust wire names.

**Review check:** Confirm the Rust ID, serialized wire name, backend label, Settings help entry, and frontend selector entry agree for both providers.

### Task 2: Implement provider-specific catalogs and request routing

**Files:**

- Modify: `src-tauri/src/agent/providers/mod.rs`

**Interfaces:**

- `ProviderHandle::list_models` returns the existing `Vec<ModelInfo>` shape for both APIs.
- `ProviderHandle::verify` validates each API key without generating tokens.
- `ProviderHandle::completion_model` returns a streaming Rig model for the selected model ID.

- [x] Build OpenCode Go’s completion client against `https://opencode.ai/zen/go/v1`. Discover models from that base’s `/models` route, or from a saved custom endpoint’s `/models` route.
- [x] Parse provider model rows into `ModelInfo`, preserving the model ID, optional display name, and optional context length. Authenticate catalog requests with the saved bearer key.
- [x] Build Command Code’s OpenAI-compatible catalog request against `<endpoint>/models`. Keep entries that advertise Chat Completions or Anthropic Messages in `supported_endpoints`; exclude entries that only advertise System One.
- [x] Route Command Code model IDs containing the Claude family through the Anthropic Messages client, with the documented bearer authentication. Route other listed chat models through OpenAI Chat Completions.
- [x] Make OpenCode Go verification use its actual model catalog route, rather than Rig’s default `/models` path under the Chat Completions base.
- [x] Preserve the existing typed provider error mapping and redaction for catalog and request failures.
- [x] Keep custom endpoint overrides on the documented `<endpoint>/models` route.

**Review check:** Walk each default URL through the client’s appended path: Go chat must resolve to `/zen/go/v1/chat/completions` and Go discovery to `/zen/go/v1/models`, and Command Code chat/catalog to `/provider/v1/chat/completions` or `/provider/v1/messages` and `/provider/v1/models`.

### Task 3: Attach stable Go sessions and enforce chat-only support

**Files:**

- Modify: `src-tauri/src/agent/providers/mod.rs`
- Modify: `src-tauri/src/agent/runtime/mod.rs`

**Interfaces:**

- Add `ProviderHandle::with_conversation_id(self, conversation_id: &str) -> Self`; it stores a session value only for `ProviderId::OpenCodeGo`.
- Runtime provider construction calls `with_conversation_id(&conversation.id)` before building the completion model.
- OpenCode Go request construction emits `x-opencode-session` with the stable `ses_<conversation-id>` value.
- `ProviderHandle::embedding_model` rejects both new provider IDs.

- [ ] Add an optional session ID field to `ProviderHandle` and a consuming builder that sets it for OpenCode Go as `format!("ses_{conversation_id}")`.
- [ ] Configure the OpenCode Go completion client with that request header. Leave API key verification and model catalog calls independent of the chat session.
- [ ] Pass the conversation ID from the existing runtime construction point to the provider handle; do not use the per-run ID, which changes between turns.
- [ ] Explicitly reject embeddings for `OpenCodeGo` and `CommandCode` before building an OpenAI-compatible embedding model.

**Review check:** Trace two runtime turns for the same conversation and confirm they construct the same header value; confirm a different conversation ID produces a different value.

### Task 4: Document and prepare the PR

**Files:**

- Modify: `docs/architecture.md`
- Include: `docs/superpowers/specs/2026-11-16-opencode-commandcode-providers-design.md`
- Include: `docs/superpowers/plans/2026-11-16-opencode-commandcode-providers.md`

- [ ] Update the provider architecture section with the two provider IDs, the Go session header/catalog-path difference, and Command Code’s model-aware Chat Completions/Messages routing.
- [ ] Review the complete changed diff for matching provider names and endpoint paths, secret-free strings/logging, generated binding consistency, and chat-only embedding behavior.
- [ ] Commit the implementation and plan with a focused feature commit.
- [ ] Push `codex/add-opencode-commandcode-providers` and create a review-first pull request targeting `master`; include the feature summary and state that tests were not run.

---

**Execution note:** Tasks 1 and 2 are implemented in this PR. Task 3 (the `x-opencode-session` header and the chat-only embedding guard) remains a follow-up and is not implemented here. Validation is source/diff review plus the repository's existing typecheck, lint, and test commands.
