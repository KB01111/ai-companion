# Full desktop workspace and separate companion

Approved user plan, implementation record. Base: latest origin/master on 2026-11-02.

## Global constraints

- Preserve all current provider, approval, persistence, cancellation, pagination, recovery, context-budget and security behavior.
- Retain React 19, Tauri 2, assistant-ui and existing dependencies; no framework replacement or unrelated refactoring.
- Explicit persistent windows: main and companion. Independent active chats and drafts; shared history and global settings.
- Normal launch/reopen opens main; hotkey opens/toggles companion only; Windows autostart opens neither.
- Preserve configurable Alt+Space and existing conflict fallback. Tray left-click opens main; right-click includes exact text Open companion window.
- Refine existing charcoal/aurora visual system, including light/system themes, accessible keyboard controls and reduced motion.
- User update: use Phosphor icons throughout both windows, replacing Lucide with the official React package.
- Use RTK for shell commands. Work only on codex/full-desktop-workspace. Do not push or publish without a later user request.
- Follow focused test-first cycles for meaningful behavior. Cargo builds/tests may reuse CARGO_TARGET_DIR=D:\D-Projekt\KB-LLM\src-tauri\target to avoid duplicating large artifacts.

### Task 1: Native two-window lifecycle and window-aware frontend integration

Create two persistent Tauri windows labelled main and companion. Main defaults to 1180x800 logical pixels, minimum 760x560, companion 420x600 with existing small-screen constraints. Both start hidden until their own frontend reports ready; ordinary launch shows main only, autostart shows neither. Reopen via single-instance activation shows main. Queue explicit navigation until its destination is ready, including explicit activation during autostart boot. Independent native geometry/focus/readiness/visibility state and per-label persistence. Clamp to available work area with mixed-DPI and monitor changes. Migrate valid legacy expanded geometry to main; old panel preferences never force main into a small layout.

Tray left-click opens main. Right menu: Open AI Companion, Open companion window, New conversation, Settings, separator, Quit AI Companion. New conversation and Settings target main. Existing configurable Alt+Space/fallback controls companion exclusively: show when hidden, raise behind other windows, hide when focused. Closing either window only hides itself; Escape and hide-on-blur apply only to companion, after overlays/native dialogs. Pinning applies to companion only. Global Quit retains cancellation/unsaved recovery and reveals an actionable window on failure. Notifications consider both windows and remain centralized.

Add typed main navigation/window-control commands; app_ready and native dialogs derive caller role from injected webview identity instead of trusting a supplied arbitrary label. Scope native visibility/navigation events to their target and update frontend listeners accordingly. Update capabilities, manifests, bindings and invariant tests for exact main/companion permissions with existing restrictions. Scope graphics visibility independently.

Add frontend window-role detection and common role-aware helpers without a browser routing dependency. Keep existing layout functional in both roles as an intermediate step. Ensure normal main Escape/blur does not hide it, and companion settings opens main. Preserve existing size-mode aliases until UI task replaces controls. Maintain separate lastMainConversationId and lastCompanionConversationId settings (legacy lastConversationId seeds main). Conversation creation/deletion must not overwrite the other window's selection; per-window bootstrap selects its own last thread. Typed showMain navigation accepts a conversation ID, settings section, or new-conversation target and queues appropriately. Provide working main minimize/maximize/restore/hide helpers for Task 3. Record exact interfaces in report.

Start with failing tests for routing/readiness and settings migration, then implement. Run focused tests, full frontend suite/typecheck and relevant Rust tests/format/check. Commit changes and report evidence. Task report goes to this plan's .superpowers/sdd workspace. Do not push.

### Task 2: Shared conversation observation and safe concurrent runs

Keep both windows' active conversation and composer drafts independent. Share history and settings. Open in app selects the companion's existing conversation in main, including active responses; it must preserve both drafts and must not cancel/restart a provider request. Reuse Task 1 window-role/navigation commands.

Retain existing assistant-ui runtime/rendering and backend persistence. Add typed active-run snapshots and observation events for passive views, using existing run IDs and sequence numbers. Subscribe before snapshot attachment, buffer and discard older/duplicate events, reconcile authoritative terminal content, and refresh after gaps/reconnect. A snapshot includes current assistant content, last sequence, run ownership, and pending approval/context/usage state needed to attach mid-run. Streams continue while either native window is hidden. Keep owner runtime mounted when changing layout/view. Use existing converters where possible; a display-only external-store runtime is acceptable for passive message rendering while the original runtime and draft remain mounted.

Replace same-conversation automatic cancellation on start with an atomic admission check under the runtime lifecycle lock. A second simultaneous request returns a clear busy error and never persists a duplicate turn or cancels the first; allow independent conversations concurrently. Gate send/edit/regenerate while another run owns that conversation and allow native Stop. Only the initiating window executes frontend interface actions. Approvals remain exact-parameter single-use and synchronize resolutions; either window may Stop or resolve the displayed approval, with no duplicate tool execution. Unsaved-answer save/discard state synchronizes and preserves current backend lifecycle protection.

Broadcast committed settings/provider metadata/history mutations to both windows, excluding credentials. Avoid stale response overwrites during concurrent settings changes. Refresh loaded history/search, selected conversation metadata and visible messages after external writes; clear deleted selections in both windows. Native data replacement/restart retains protections covering both windows. Do not expose broad permissions or add new dependencies.

Start with failing admission/observation/synchronization tests, implement, run focused Rust and frontend tests and full frontend suite/typecheck. Regenerate bindings and permission invariants if new commands/events added. Record exact interfaces for UI task, commit and report evidence in task report. Do not push.

### Task 3: Complete main workspace and polished companion UI

Use Task 1 explicit window role/navigation and Task 2 synchronization interfaces. Keep the conversation runtime and draft alive across settings/sidebar/layout changes. Main: persistent 240px conversation sidebar, New conversation, search, paginated history, selected item, rename/delete, provider status and Settings. Under 960px use an accessible focus-trapped sidebar drawer. Main chat reading width up to 800px; clear conversation heading; bottom composer with model/workspace controls. Working minimize, maximize/restore, close/hide and dragging. Main has no companion size/pin controls.

Replace main settings dialog with a dedicated view containing General, Providers, Commands, Appearance, Data, About. Reuse the existing settings forms. Move theme into Appearance alongside graphics; companion-specific shortcut/pin/blur preferences are clearly labelled. Give export, backup, restore, diagnostics and reset their own Data section instead of burying under About. Returning from settings restores current chat and draft. Preserve old graphics section identifier as an alias if needed for compatibility; include data in typed section validation and interface tools.

Companion retains compact chat, history access, New conversation, model/workspace controls, pin, hide, Settings that opens main, and Open in app. Open in app selects current thread without copying or overwriting either draft. If unsent new thread has no persisted ID, open main normally and retain the draft. History drawer must provide search/pagination/actions at narrow widths.

Refine charcoal surfaces/subtle aurora tokens, typography, spacing, borders, selected/hover/disabled/focus states and icon target sizes. Keep reading surfaces calm and text legible, including light/system themes. Preserve all existing chat actions, tool approvals/diffs, context warnings, unsaved answers and error recovery. Audit onboarding, provider setup/testing, model selection, streaming, Stop, message actions, history, settings and data flows for useful loading/empty/failure/retry states. Render only working controls; no fake/stub feature buttons. Keyboard navigation, accessible names, dialogs/drawers with correct focus management, reduced motion and readable contrast required.

Start with meaningful failing navigation/draft/state tests, implement using existing components/dependencies, verify focused tests and full type/lint/frontend/build. Commit and write report with interfaces/validation and any remaining native acceptance requirements. Do not push.

### Task 4: Integrated verification, native acceptance and documentation

Inspect the combined result against the approved plan, address integration defects with focused regression tests, and extend native E2E coverage for both windows. Verify launch/reopen/autostart, exact tray routing, hotkey and conflict fallback, independent close/Escape/blur/pin, queued navigation and focus restoration. Verify independent chats/drafts, shared history/settings, Open in app during active response, conflicting sends, concurrent distinct chats, approvals/Stop, unsaved persistence and recovery protections.

Run required repository quality gates: frontend typecheck, lint, formatting, tests, unused-code check, build; Rust format, clippy, tests, permission/binding drift checks, dependency check as supported; native Windows release/debug build and E2E. Never claim a check passed without its output. Real providers require available user credentials; do not invent success or transmit credentials. Preserve isolated profiles and credential namespaces for acceptance, never reset or modify the user's actual app data. Reuse existing isolated runtime fixtures where available.

Use actual UI screenshots to visually inspect main and companion in dark/light, at wide/narrow dimensions, with empty/populated history, long/code messages, dialogs and keyboard focus. Check reduced motion and monitor/DPI behavior when hardware permits. Do not use Superdesign cloud generation without authentication; local existing design system is approved. Fix visual/integration defects within approved scope, and explicitly record anything that cannot be exercised on this machine. Update README/architecture/verification notes to describe actual two-window behavior and validation evidence. Commit the complete checked result. Do not push or publish. Write report in plan workspace.
