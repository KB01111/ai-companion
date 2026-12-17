---
name: Helios AI
description: A Windows chat workspace with a floating companion, graphite and paper surfaces, and a single action accent.
colors:
  primary: "oklch(0.56 0.2 258)"
  on-primary: "oklch(0.985 0 0)"
  focus-ice: "oklch(0.76 0.13 245)"
  link-ice: "oklch(0.82 0.1 240)"
  glow-blue: "oklch(0.62 0.19 258)"
  glow-ice: "oklch(0.88 0.06 230)"
  glow-indigo: "oklch(0.54 0.18 282)"
  night-base: "oklch(0.205 0.011 262)"
  night-chrome: "oklch(0.178 0.01 262)"
  night-panel: "oklch(0.178 0.01 262)"
  night-popover: "oklch(0.25 0.013 262)"
  night-raised: "oklch(0.265 0.014 262)"
  night-lifted: "oklch(0.31 0.016 262)"
  hover-wash: "oklch(0.29 0.02 262)"
  paper: "oklch(0.992 0.002 258)"
  paper-panel: "oklch(0.967 0.004 258)"
  ink: "oklch(0.2 0.01 260)"
  text: "oklch(0.955 0.003 270)"
  text-muted: "oklch(0.72 0.01 270)"
  hairline: "oklch(0.85 0.04 250 / 9%)"
  field-edge: "oklch(0.85 0.04 250 / 12%)"
  danger: "oklch(0.7 0.17 22)"
  caption-close: "oklch(0.55 0.21 25)"
  success: "oklch(0.74 0.14 160)"
  warning: "oklch(0.8 0.14 80)"
typography:
  greeting:
    fontFamily: "Segoe UI Variable Text, Segoe UI Variable, Segoe UI, system-ui, sans-serif"
    fontSize: "2rem"
    fontWeight: 600
    lineHeight: 1.25
    letterSpacing: "-0.03em"
  heading:
    fontFamily: "Segoe UI Variable Text, Segoe UI Variable, Segoe UI, system-ui, sans-serif"
    fontSize: "1.5rem"
    fontWeight: 600
  thread:
    fontFamily: "Segoe UI Variable Text, Segoe UI Variable, Segoe UI, system-ui, sans-serif"
    fontSize: "15px"
    fontWeight: 400
    lineHeight: 1.7
  body:
    fontFamily: "Segoe UI Variable Text, Segoe UI Variable, Segoe UI, system-ui, sans-serif"
    fontSize: "14px"
    fontWeight: 400
    lineHeight: "24px"
  title:
    fontFamily: "Segoe UI Variable Text, Segoe UI Variable, Segoe UI, system-ui, sans-serif"
    fontSize: "0.8125rem"
    fontWeight: 600
    letterSpacing: "-0.015em"
  label:
    fontFamily: "Segoe UI Variable Text, Segoe UI Variable, Segoe UI, system-ui, sans-serif"
    fontSize: "0.75rem"
    fontWeight: 500
    lineHeight: "1.25rem"
  code:
    fontFamily: "Cascadia Code, Cascadia Mono, Consolas, SFMono-Regular, monospace"
    fontSize: "11px"
    letterSpacing: "-0.025em"
rounded:
  sm: "6px"
  md: "8px"
  lg: "12px"
  xl: "18px"
  2xl: "24px"
  row: "10px"
  companion: "16px"
  composer: "20px"
  pill: "9999px"
spacing:
  chrome-tight: "4px"
  chrome-sm: "8px"
  chrome-md: "12px"
  control-xs: "24px"
  control-sm: "32px"
  control-md: "36px"
  control-lg: "40px"
components:
  button-primary:
    backgroundColor: "{colors.primary}"
    textColor: "{colors.on-primary}"
    typography: "{typography.body}"
    rounded: "{rounded.md}"
    padding: "8px 16px"
    height: "36px"
  button-primary-hover:
    backgroundColor: "oklch(0.56 0.2 258 / 90%)"
  button-secondary:
    backgroundColor: "{colors.night-raised}"
    textColor: "{colors.text}"
    rounded: "{rounded.md}"
    padding: "8px 16px"
    height: "36px"
  button-ghost:
    backgroundColor: "transparent"
    textColor: "{colors.text}"
    rounded: "{rounded.md}"
    padding: "8px 16px"
    height: "36px"
  button-outline:
    backgroundColor: "{colors.night-base}"
    textColor: "{colors.text}"
    rounded: "{rounded.md}"
    padding: "8px 16px"
    height: "36px"
  input:
    backgroundColor: "{colors.night-raised}"
    textColor: "{colors.text}"
    rounded: "{rounded.md}"
    padding: "4px 12px"
    height: "36px"
  companion-pill:
    backgroundColor: "{colors.night-popover}"
    textColor: "{colors.text}"
    width: "144px"
    height: "48px"
    rounded: "{rounded.pill}"
    padding: "4px"
  companion-bar:
    backgroundColor: "{colors.night-popover}"
    textColor: "{colors.text}"
    height: "56px"
    rounded: "28px"
    padding: "8px 90px 8px 54px"
  composer-shell:
    backgroundColor: "{colors.night-raised}"
    textColor: "{colors.text}"
    rounded: "{rounded.composer}"
    padding: "10px"
  titlebar:
    backgroundColor: "{colors.night-chrome}"
    textColor: "{colors.text}"
    height: "48px"
  chrome-button:
    backgroundColor: "transparent"
    textColor: "{colors.text}"
    rounded: "{rounded.sm}"
    size: "32px"
  window-caption:
    backgroundColor: "transparent"
    textColor: "{colors.text}"
    rounded: "0px"
    width: "46px"
  window-caption-close-hover:
    backgroundColor: "{colors.caption-close}"
    textColor: "oklch(0.985 0.003 25)"
  sidebar-item:
    backgroundColor: "transparent"
    textColor: "{colors.text}"
    rounded: "{rounded.row}"
    height: "36px"
  setting-value:
    backgroundColor: "{colors.night-base}"
    textColor: "{colors.text}"
    typography: "{typography.label}"
    rounded: "{rounded.pill}"
    padding: "1px 8px"
---

# Design System: Helios AI

## Overview

**Creative North Star: Chat beside your work**

Helios keeps a conversation within reach while the owner works in another Windows app. A small pill opens the current draft or recent chats. The companion handles a quick exchange. The main workspace gives longer replies, tools and settings more room.

- Keep the message field and the current conversation easy to find at every size.
- Group secondary controls behind a single menu when space is tight.
- Use graphite in the dark theme and cool paper in the light theme. Let the chosen accent identify actions and focus.
- Keep the editor mounted when the window changes shape. The two windows retain independent drafts.

## Colors

The values above describe the Midnight preset. Fresh settings start on **Clean**: true neutral greys, monochrome actions and one quiet blue for links and focus. Use semantic variables from `src/styles/tokens.css` for every component. Switching presets changes the accent, mark and background artwork together.

### Primary and secondary

Use Primary for Send and the main action in a dialog. Use the higher-lightness Link and Focus Ice tokens for small marks, links and focus in the dark theme. The light theme supplies darker equivalents. The Aurora trio belongs to the background artwork and activity line. The sun, orbit and spark in the Helios mark use their own three logo tokens.

### Neutral

| Surface                   | Dark                        | Light                  |
| ------------------------- | --------------------------- | ---------------------- |
| Reading area              | Night Base                  | Paper                  |
| Sidebar and settings rail | Night Panel                 | Paper Panel            |
| Composer                  | Night Raised at 92% opacity | Popover at 94% opacity |
| Floating controls         | Night Popover               | Light popover          |
| Body text                 | Text                        | Ink                    |

A subtle hairline separates regions. Active rows use a full-width tint and stronger type. Use the quieter hover wash for the row under the pointer. Disabled controls retain their shape and lose emphasis.

### Status

Pair Warning with an approval icon and “Waiting for you”. Pair Danger with an error message and recovery action. Reserve Success for a completed action. The one-pixel line under the titlebar follows real agent events. It disappears at rest.

**One primary action.** Use a single strong fill in each group of related actions.

## The Clean preset

**Clean** is the plain-assistant look, and what fresh settings start on. It switches chroma off at the source — `--accent-k: 0` and `--tint-k: 0` — so no surface, border, hover wash or chrome tint carries a hue, then overrides the few tokens that must still say something:

- **Surfaces:** true greys, a step lighter than the tinted presets in dark (`--surface-0` at L 0.245 against Midnight's 0.135). The light theme is near-white at 0.995.
- **Actions:** monochrome. `--primary` is near-black in the light theme and near-white in the dark one, with `--primary-foreground` the inverse, so the send button is a black circle on a white page and a white circle on a dark one.
- **One quiet blue:** `--link` and `--ring` keep a light-theme `oklch(0.48 0.16 255)` and a dark-theme `oklch(0.8 0.11 250)`, so links stay recognisable as links and focus reads the same on both grounds. Nothing else uses a hue.
- **Selected rows:** neutral (`--row-active` from the foreground, not from the link), so a chosen conversation is position and a hairline rather than a blue tint.
- **Rain and wash:** `--bg-rain: 0.4` and `--bg-curtain: 0.18`, so the glyph rain survives as a sparse grey drift under a soft wash rather than a coloured field.

**The Monochrome Exception.** Clean deliberately breaks the One Blue Rule (its action is not a hue at all) and the Preset Parity Rule (near-black and near-white are its primaries, at L 0.24 and 0.96, not the shared 0.5). It also breaks the Navy Tint Rule by removing the tint instead of lowering it. These three exceptions belong to Clean alone: every other preset keeps its colours as they were, and a change that gives another preset a monochrome primary is wrong.

**The Rain Rule.** The animated background is the product's signature, so a preset may thin it but may not remove it: `--bg-rain` (how much of the glyph rain) and `--bg-curtain` (how much curtain) are the only two knobs, and both are read by the render worker as numbers.

## Typography

Segoe UI Variable Text keeps the chat and Windows chrome visually related. Fall back through Segoe UI Variable, Segoe UI and the system stack. Use Cascadia Code or Consolas for code and command output.

| Role                                        | Size | Treatment                         |
| ------------------------------------------- | ---- | --------------------------------- |
| Main greeting                               | 32px | Centred, semibold, balanced lines |
| Companion greeting and page headings        | 24px | Semibold, tight tracking          |
| Workspace conversation                      | 15px | 1.7 line height, user-adjustable  |
| Body and conversation titles in the sidebar | 14px | Regular                           |
| Companion title and navigation              | 13px | Medium or regular                 |
| Captions and model controls                 | 12px | Medium, muted                     |
| Code labels                                 | 11px | Monospace                         |

**Selectable content.** Keep messages, code and input text selectable. Restrict drag regions to chrome and handles.

## Layout

### Floating companion

The native window fits a 144 × 48 logical pixel pill with three equal action areas and two short separators. The left button opens the current chat, the middle opens recent chats and the chevron hides the pill until the next summon. Drag from any of the three areas. Keep the saved floating preference unchanged when hiding it once.

An empty compact chat opens as a 56px-high bar with 28px corners. Use the Helios mark as a drag handle and “Ask Helios…” as the prompt. A short divider separates the draft from Expand and Collapse. Keep both controls in place as the 32px Send button appears for text or attachments. Use an 88% opaque surface without a frame or focus glow. Keep the text caret and keyboard focus on controls visible. Use a solid surface with reduced transparency or forced colours. Let the bar grow vertically as the draft wraps.

The first message or a dialog opens room for the conversation. The default panel is 420 × 600, with a 320 × 360 minimum where the work area permits. Anchor the reveal to the pill and keep it inside the monitor work area.

The 44px chat header keeps history, new conversation, title, Open in app, options and collapse visible. The options menu contains expansion, pinning and settings. Escape dismisses an open menu or dialog first, then returns the chat to the pill. With the floating preference off, it hides the companion. The default shortcut is Alt+Space.

### Workspace

The main window starts at 1180 × 800. A 48px titlebar holds the Helios mark and wordmark, conversation title and standard Windows caption buttons. Keep the 46px-wide captions square and full height. Dim inactive chrome. Preserve Snap Layouts, the close hover colour and a usable drag region.

At 960px and above, the sidebar occupies 256px or collapses to 56px. Below that, history opens in a drawer and settings stays in the titlebar. Centre the welcome and composer in a 45rem column. Conversations use up to 48rem. The latest message stays clear of the sticky composer.

## Elevation & Depth

Use a darker rail than the reading surface in Midnight. The main reading layer covers 90% of the background in this preset. The sidebar covers 94%. Keep the animated artwork faint behind text. The companion uses a 97% opaque surface and omits the workspace artwork.

- **Soft** gives the main composer a slight lift.
- **Pop** separates menus and dialogs from the content they cover.
- **Focus** combines a 2px ring with an outer tint. Keep a visible system outline in forced colours.

**Transparent footer.** Keep the sticky footer clear. Only the composer draws a surface over the thread.

## Shapes

Use 6px corners on compact chrome buttons, 8px on standard buttons, 10px on conversation rows and 12px on menus. The companion frame has 16px corners. Use 20px on the composer and outgoing messages, with a 6px lower-right corner on the latter. Fully round the floating pill, send control and small value badges.

## Components

### Composer and messages

Give the composer 10px padding. Start its tool row with Add files and tools, followed by model, profile and web search. Attachments, voice, images and context remain available through the tools menu. Keep the send or stop button at the trailing edge. In a narrow window, shorten the model label and let extra controls scroll horizontally.

On an empty workspace, place the compact orb above a time-aware greeting. The companion uses a single question. Starter prompts below the composer fill the draft and leave it ready for editing. A missing provider calls for a setup action. A failed provider load calls for Retry.

Align user messages to the right in a bubble tinted with the accent (`--user-bubble`, 7% of primary in light, 14% in dark, with a matching hairline edge); it stays a muted step, never a second solid blue. Send carries the primary lift: a lit top edge and a glow in its own colour. Let assistant text sit directly on the reading surface. Keep message actions near the relevant reply. Retain the accessible run status and approval controls when a conversation opens in both windows.

### Controls and navigation

Use 24, 32, 36 and 40px controls with 4, 8 and 12px gaps. Give icon-only buttons accessible action names and visible focus. Use muted Phosphor icons for navigation. Keep an active selection recognizable without colour.

The sidebar begins with New conversation and search. Group history by recency, with pinned conversations first. Keep Deployments, DevOps, Plugins and Settings near the bottom, alongside shortcuts to the companion and commands. Conversation rows are 36px tall. Collapsed controls keep their names in tooltips.

### Settings and workspace pages

Lead with the section icon, a 24px title, one line of guidance and a divider. Use a left navigation list where the settings container has 42rem of space. Use the section selector below that width. Separate related fields with hairlines, align controls to the right and allow them to wrap below their labels. General settings includes Show companion beside the group heading. DevOps actions follow the same labelled row pattern.

### Brand, motion and accessibility

Use the shared geometry in `src/components/brand/mark-geometry.mjs` for the mark. Let the main workspace background respond to agent activity and the user's graphics preferences. Use the CSS fallback when the GPU renderer is unavailable.

A sent message grows out of the composer: the composer's surface carries the text into the new bubble over 340ms with `--ease-flow`, then the real bubble takes over. The composer's "+" opens as a morph menu, its clip growing from the button's circle into the panel while the "+" turns into the close "×" in the same spot. The pill's item under the pointer or focus widens and shows its label. Greetings arrive word by word out of a soft blur, and the model name rolls over when the model changes. These pieces live in `src/styles/motion-kit.css`, adapted from skecher-ui and affectUI. Four more come from beUI (`src/components/motion/`, styles in `src/styles/beui-motion.css`): a dot that hops between Settings sections on a curved spring, a rail of ticks on the thread's right edge that previews each of your prompts and forms a small pyramid under the pointer, a changed-files tree in the patch review whose folders spring open, and plugin and connector details that open on a weighted spring and lift the open row into its own card. The Snapshot Toolbar (Ctrl+Shift+S, or the camera in the pill) keeps the motion of its transitions.dev original: a pill sliding between modes, an Options menu growing from its trigger, and Snap morphing letter by letter into Snapped! (`src/styles/snapshot.css`).

Reveal the chat by clipping its final layout from the previous window bounds over 180ms with `--ease-flow`. Avoid resizing the native window on every frame. Message arrivals also take 180ms. Use 120ms for pointer feedback and 260ms for longer panel transitions. Disable animation under reduced motion and forced colours. Hidden views pause their effects.

## Do's and Don'ts

### Do:

- Do keep the pill movable and all three actions reachable by keyboard.
- Do check the 320px companion, narrow workspace, both themes and custom text sizes.
- Do keep drafts and active runs intact when changing presentation.
- Do use the same accessible labels for shared actions in both windows.

### Don't:

- Don't leave a full-size transparent window over the user's work when docked.
- Don't auto-send starter prompts or start recording from the floating control.
- Don't put artwork behind companion text or hide essential actions until hover.
- Don't use colour or animation as the only indication that a run needs attention.
