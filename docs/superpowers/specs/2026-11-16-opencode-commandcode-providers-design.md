# OpenCode Go and Command Code Provider Design

Date: 2026-11-16

## Goal

Add OpenCode Go and Command Code as separate API-key providers in Helios AI. Users can save each key in Settings, test it, discover its chat models, and use a selected model in the existing conversation flow.

## Decisions

### Provider identity and credentials

Add first-class provider IDs `opencode-go` and `command-code`. Each gets its own Windows Credential Manager entry, model-cache key, connection test, and optional endpoint override. Continue using the existing provider status and error handling paths so the UI never reads a saved secret.

### OpenCode Go

- Use `https://opencode.ai/inference/go/openai/v1` for OpenAI Chat Completions requests.
- Fetch its model catalog from `https://opencode.ai/inference/go/v1/models`; this path differs from the completion base URL.
- With the default endpoint, use OpenCode’s separate catalog route. If the user saves a custom endpoint, treat it as an OpenAI-compatible base URL and discover models at its `/models` route.
- Send `x-opencode-session` on each chat request. Derive its stable value from the conversation ID so the same conversation reuses the same Go session.
- Use the OpenAI-compatible Chat Completions route for the app’s text and tool requests.

OpenCode documents the Go base URL, model endpoint, and required session header in its [harness documentation](https://opencode.ai/docs/console/harnesses/).

### Command Code

- Use `https://api.commandcode.ai/provider/v1` and its `/models` catalog.
- Use the catalog’s `supported_endpoints` metadata to show only chat-compatible models, excluding entries that only support Command Code’s non-chat System One endpoint.
- Use OpenAI Chat Completions for OpenAI and open-model entries.
- Route Claude model IDs through Anthropic Messages. Use the API key with the documented bearer authentication and preserve the required Messages request shape.

Command Code documents the catalog metadata and OpenAI and Anthropic-compatible routes in its [Provider API documentation](https://commandcode.ai/docs/provider).

### Settings and model selection

Add provider help text and entries to provider ordering. The existing Settings flow remains: enter a key, test it, save it only after a successful test, load models, and choose a model. Both IDs appear in the provider selector and keep independent credentials and model caches.

### Errors and capability scope

Reuse provider error classification and redaction. Keep provider endpoint validation and overrides. Use provider catalog context limits when available, otherwise existing model-family fallbacks. This change adds chat-provider support only; it does not configure embeddings, image generation, transcription, or other capability services.

## Alternatives considered

1. **First-class provider IDs (chosen):** keeps API keys, model lists, and settings independent, and supports Go’s required request header plus Command Code’s two chat protocols.
2. **OpenAI endpoint presets:** smaller code change, but shares the OpenAI key slot and cannot correctly represent Go sessions or Command Code’s Claude Messages route.

## Validation plan

Review provider ID serialization, secure credential naming, endpoint paths, model filtering/routing, UI labels/order, and the changed diff. No test code or test execution is included in this feature scope.

