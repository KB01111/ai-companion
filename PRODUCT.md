# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

Helios AI is a Tauri desktop app: a React UI rendered in a WebView2 window on Windows 11. The platform is recorded as `web`, with Windows-native conventions (window chrome, caption controls, native typography, tray, global hotkey) binding on top of it.

## Users

One person: the owner, using Helios on their own Windows 11 PC as a personal daily AI assistant. Use is frequent and short (quick chats and small tasks) with occasional longer working sessions in the main workspace. No other audience is designed for yet; a wider release is not a stated goal.

## Product Purpose

A local desktop AI workspace plus a separate Alt+Space companion window. It gives the owner one place to talk to the model providers they choose, keep durable conversation history, and hand the assistant bounded tasks (files, search, voice, images, automation) under explicit approval. Success is that it is reliably there for the quick question and equally dependable for a long session, without getting in the way of other work.

## Positioning

The Alt+Space companion: a second, independent chat window summoned by a global hotkey, sharing history and settings with the main workspace. "Open in app" continues the same active conversation without restarting work, and both windows can Stop or resolve the same approval. A neighbouring chat app that lives in a single window or tab could not truthfully offer this.

## Operating Context

- Windows 11 desktop, running alongside the owner's other work. The companion is opened over whatever they are doing, so it must be quick to reach and easy to dismiss.
- Closing a window hides it; the tray menu's Quit exits. Main and companion drafts stay independent, and Settings is a dedicated workspace view (Back to chat or Escape restores the draft).
- Provider API keys live in Windows Credential Manager. Providers include OpenAI Responses, Anthropic, OpenRouter, local OpenAI-compatible servers, and signed-in accounts through CLIProxyAPI.

## Capabilities and Constraints

- Durable conversations with branches, archive/pin, search and paged history; projects, presets, knowledge observations and approval-gated memories.
- Attachments (text, documents, PDF, images, OCR), dictation, voice, and image generation and editing; paid actions show an explicit preview first.
- Optional MCP connectors, local schedules, and controlled browser/Windows-UI automation, each behind exact per-action approvals that can be stopped and revoked at any time.
- Workspace writes always show a diff; approved commands run in a sandbox with no unrestricted shell fallback.
- Local-first: no telemetry, analytics or billing. Missing optional configuration disables only that capability and explains how to set it up.
- Per the README the app is a development candidate, not a qualified production release; full Python analysis is known failed and disabled and must not be presented as available.

## Brand Commitments

- Name: Helios (Helios AI), with the existing app icon retained.
- Personality: calm, approachable, unobtrusive; dependable and quietly recognizable in everyday use.
- Native Windows typography for window chrome and familiar, legible caption controls.
- Do not use Sony/PlayStation names, logos or face-button symbols.

## Evidence on Hand

- README.md and docs/ describe capabilities and policies (attachments, voice and images, vector storage, knowledge base, upgrade compatibility, release qualification).
- Real working app and settings; no testimonials, customers, benchmarks or usage numbers exist and none should be invented.
- `.impeccable.md` holds earlier visual design notes. It predates this file and is not product truth; its visual content is for new-work or `document` to reconcile.

## Product Principles

- The conversation comes first; chrome orients without competing for attention.
- Quick access and a long session are equally first-class, and the two windows behave as one product.
- The user's draft, window state and current work are never sacrificed to a refresh, a switch or an approval.
- Nothing consequential happens without clear, exact consent, and the user can always stop it.
- Absence is explained, not hidden: an unconfigured or unavailable capability says what it needs.

## Accessibility & Inclusion

Keyboard focus, resizing and dragging must keep working, and active, selected and pressed states must stay clearly distinguishable. No further product-specific standard has been established.
