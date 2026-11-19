# Helios AI — unreleased integration update

- New **Settings → Knowledge**: choose an embedding model, add files or notes to a local vector index, and let Prime search them in Personal chats. Off until switched on. See [knowledge base](knowledge-base.md).
- Signed identity-enabled installers register Helios AI in Windows' Copilot-key picker. Windows retains control of the user's selected app.
- Normal builds enable in-app checks and confirmed installation of signature-verified updates from Settings → About. Release files must be published separately before downloads are available.
- The animated background now follows the theme: its colours come from the active accent, and it leans toward the pointer. A new transparent GPU overlay (Settings → Appearance → Interface effects) adds a glowing edge to the message box and running tool cards, an approval pulse, and a live orb while the assistant works. A still or CSS version is shown when WebGPU or the setting is off.
- New **Accent** setting (Aurora, Ember, Forest, Rose, Graphite) for the interface, background and effects.
- New default accent, **Midnight**: near-black navy surfaces, a vivid blue for actions, and a background of drifting bubbles in three depth layers: distant glinting specks, ray-traced soap bubbles in focus (per-pixel sphere hits with Fresnel reflection of a lit studio, front and back film reflections, and thin-film interference colours that drain and swirl), and soft out-of-focus bokeh in front. Render scales were raised (High 0.9, Balanced 0.75, Eco 0.5) so the thin rims stay crisp; auto-tuning still lowers them and drops bubble layers when the frame rate cannot be held. Existing installs that used Aurora move to Midnight once; Aurora and the other presets stay available and a later choice sticks.
- Bubbles are now always present in every accent, denser while the assistant works. Tools change the background: sonar rings during a web search, a scanning band while reading files, folders or the knowledge base, streaming columns while running commands or analyses, and swelling colour-cycling bubbles while creating images. Reduced motion keeps a still frame; the CSS fallback has its own rising bubbles and a sonar pulse.
- Interface polish: the content and sidebar let a little more of the background through, theme and accent changes cross-fade, the conversation drawer slides in from the side, the scroll-to-bottom button fades instead of popping, one focus ring is used throughout, the "Stop responding" button matches the other composer buttons, and Settings → Appearance is grouped into Look and Background cards with a sliding quality control and an intensity readout.
- Background FPS now identifies submitted frames and explains that GPU execution time is not measured. The WebGPU renderer remains active.
- **High-refresh performance:** the WebGPU renderer now asks for the **high-performance adapter** instead of pinning the integrated GPU that also drives the display, draws the aurora, glyph rain and interface effects in **one command buffer per frame**, runs the two ambient overlays at 60 Hz, rejects empty overlay pixels before any shader work, and can step quality down to 0.4 scale/one noise octave when a 120 or 240 Hz display cannot hold pacing. A software adapter is no longer used: it competed with the UI for the CPU.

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

**Known failed:** full six-library Python analysis cannot import the required pandas `_ctypes`/OLE dependency in the strictly enforced native sandbox. Installation is not qualification; analysis and analysis schedules remain disabled. Strict native limits and the closed input namespace passed their independent qualification, which does not make the full package suite pass.

**Public release gates:** two upstream notice-provenance failures; owner-provided Authenticode/updater keys and signed install/upgrade/rollback; current hosted CI, desktop/E2E/browser/UIA/visual/hardware checks; and actual configured provider/capability/MCP/OAuth service acceptance. Current work used code and owned non-GUI fixtures only. No current startup/hotkey/idle baseline comparison was fabricated. See [versioned verification](verification-2026-11-04.md) and [release qualification](release-qualification.md).

No telemetry, analytics, hosted accounts, sync, billing or automatic remote uploads. Source commits, prepared packages and fixture passes do not authorize release publication or merging.
