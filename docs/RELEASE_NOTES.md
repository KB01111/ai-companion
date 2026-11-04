# Helios AI 0.2.0 — development candidate

Helios AI combines a full Windows desktop workspace and separate Alt+Space companion. The existing artwork/layout is retained with dark blue interactive accents. Independent chats and drafts share durable history, settings, active-run observations and exact approval decisions.

This candidate adds Rig-backed OpenAI/Anthropic/OpenRouter/local chat; separately configured Tavily and OpenAI capabilities; owned attachments, PDF/document/OCR observations and explicit vision; dictation, agent voice and Realtime read-aloud; immutable image generation/editing; projects, presets, knowledge, approval-gated memories and temporary chats; MCP connectors with scoped vault credentials/OAuth PKCE; durable local schedules with inspectable approvals and one catch-up; and opt-in managed-browser/scoped Windows UI Automation actions.

Automation is explicitly targeted, typed, one-use approval-gated, cancellable and reobserved. Optional Chrome for Testing is pinned/checksummed and uses a fresh owned profile with sandboxing and denied downloads. Host windows bind process creation/window/runtime-element identity. Protected authentication, password, payment, security and Helios authority surfaces are refused. Screenshots remain local; generic CDP/JavaScript and ungranted existing browser sessions are unavailable. The policy intentionally supports a conservative subset of pages and native controls. See [usage and boundaries](../README.md#controlled-automation-boundaries).

Data/vault/updater compatibility and the original MSI UpgradeCode are preserved. Restored backups clear existing authority, disable MCP and pause schedules; automation grants are never persisted. The helper shares the app's signing identity only when an owner-signed build exists. No signing or installed acceptance is claimed here.

**Known failed:** full six-library Python analysis cannot import the required pandas `_ctypes`/OLE dependency in the strictly enforced native sandbox. Installation is not qualification; analysis and analysis schedules remain disabled. Strict native limits and the closed input namespace passed their independent qualification, which does not make the full package suite pass.

**Public release gates:** two upstream notice-provenance failures; owner-provided Authenticode/updater keys and signed install/upgrade/rollback; current hosted CI, desktop/E2E/browser/UIA/visual/hardware checks; and actual configured provider/capability/MCP/OAuth service acceptance. Current work used code and owned non-GUI fixtures only. No current startup/hotkey/idle baseline comparison was fabricated. See [versioned verification](verification-2026-11-04.md) and [release qualification](release-qualification.md).

No telemetry, analytics, hosted accounts, sync, billing or automatic remote uploads. Source commits, prepared packages and fixture passes do not authorize release publication or merging.
