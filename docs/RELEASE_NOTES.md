# Helios AI 0.2.0 — preparation notes

Text chat with OpenAI Responses, Anthropic, OpenRouter and local OpenAI-compatible models;
approval-gated workspace actions, durable conversation history, recovery controls,
Windows companion panel, tray and configurable shortcuts.

Version 0.2.0 renames the app and executable to Helios AI / `helios-ai`, retains existing data,
vault and updater identities, and adds preferred `HELIOS_AI_*` environment variables with
conflict-checked legacy aliases. Interactive accents are dark blue; existing artwork, aurora,
layout and icons are retained. See [upgrade compatibility](upgrade-compatibility.md) for the
installer migration and the required installed upgrade checks.

Prepared artifacts are not release approval. Review the exact artifact hashes and the
[qualification checklist](release-qualification.md) before publication. Owned attachments, local document/OCR
observations, native/fallback vision and explicit screenshot/Tavily research actions are implemented;
see [capability setup and limits](attachments-and-research.md). Native dictation, selected-agent voice,
Realtime read-aloud and immutable image generation/editing are implemented; see [voice and images](voice-and-images.md).
No telemetry or analytics. Updates are user initiated.
The source repository and draft artifacts may remain private; the stable updater endpoint
works only when the owner deliberately publishes reachable release assets.
