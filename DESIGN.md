---
name: Helios AI
description: A calm, near-black navy console for a personal Windows 11 AI assistant, with one vivid blue and a slow living background.
colors:
  primary: "oklch(0.56 0.2 258)"
  on-primary: "oklch(0.985 0 0)"
  focus-ice: "oklch(0.76 0.13 245)"
  link-ice: "oklch(0.82 0.1 240)"
  glow-blue: "oklch(0.62 0.19 258)"
  glow-ice: "oklch(0.88 0.06 230)"
  glow-indigo: "oklch(0.54 0.18 282)"
  night-base: "oklch(0.135 0.032 262)"
  night-chrome: "oklch(0.15 0.034 262)"
  night-panel: "oklch(0.168 0.036 262)"
  night-popover: "oklch(0.19 0.038 262)"
  night-raised: "oklch(0.208 0.04 262)"
  night-lifted: "oklch(0.258 0.044 262)"
  hover-wash: "oklch(0.25 0.05 262)"
  text: "oklch(0.955 0.003 270)"
  text-muted: "oklch(0.72 0.01 270)"
  hairline: "oklch(0.85 0.04 250 / 9%)"
  field-edge: "oklch(0.85 0.04 250 / 12%)"
  danger: "oklch(0.7 0.17 22)"
  caption-close: "oklch(0.55 0.21 25)"
  success: "oklch(0.74 0.14 160)"
  warning: "oklch(0.8 0.14 80)"
typography:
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
  composer: "16px"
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
  composer-shell:
    backgroundColor: "{colors.night-panel}"
    textColor: "{colors.text}"
    rounded: "{rounded.composer}"
    padding: "8px"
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
    rounded: "10px"
    height: "38px"
  setting-value:
    backgroundColor: "{colors.night-base}"
    textColor: "{colors.text}"
    typography: "{typography.label}"
    rounded: "{rounded.pill}"
    padding: "1px 8px"
---

# Design System: Helios AI

## Overview

**Creative North Star: "The Night Console"**

Helios is a console home screen at night: near-black navy panes, one vivid blue reserved for actions, and a slow-moving background that shows at the edges and between surfaces. It is a dependable daily tool for one person, so the system is quiet, compact and Windows-native in its chrome. Conversation content owns the screen; chrome orients and stays out of the way.

The background is the only part of the system that is allowed to be spectacular, and it earns that by reflecting real assistant activity (reading, searching, running commands) rather than decorating. It behaves as a **current**: the glyph rain bends on a slow sway, its colour drifts across the aurora trio, and it calms behind the reading column. Two quiet threads tie the interface to it: a hairline under the titlebar that carries the same current while a run is live, and replies that condense out of a soft blur as they arrive. Everything in front of it stays restrained: panes are mostly opaque so text reads first, glow belongs to the background and to focus, and motion is soft and slow. The main workspace and the Alt+Space companion share one visual language and differ only in density.

Midnight is the brand personality and the one documented here. The system also ships six other accent presets selected in Settings → Appearance: **Clean** (the default for fresh settings: true neutral greys, monochrome actions, one quiet blue for links and focus), plus Ember, Forest, Rose and Graphite, and a full light theme built from the same tokens; they change hue and chroma, never the structure described below. In dark mode every preset sits on the same near-black, accent-tinted ground as Midnight (Graphite turns the tint down, and Clean removes it).

**Key Characteristics:**

- Navy-tinted dark surfaces in four tonal steps; one saturated blue, used sparingly.
- Mostly opaque panes over an animated WebGPU background (a swaying glyph-rain current plus soft colour curtains), with a CSS backdrop of falling light streaks when the GPU is unavailable or effects are off.
- Panes read as layers through a faint lit top edge (`--edge-light`), not heavier borders.
- Native Windows typography (Segoe UI Variable) and familiar caption controls.
- Depth by tonal layering and translucent veils; soft shadows only where something truly floats.
- One focus treatment everywhere: a crisp ring plus a soft glow in the same colour.

## Colors

A cool navy ground with a single electric blue and a pale ice highlight; warm colours appear only as status.

### Primary

- **Console Blue** (`oklch(0.56 0.2 258)`): the primary action fill (send, confirm), and nothing else on a typical screen. Text on it is **On-Primary White** (`oklch(0.985 0 0)`).
- **Focus Ice** (`oklch(0.76 0.13 245)`): focus rings, text selection tint and active outlines. Lighter than the fill so it stays visible on navy.
- **Link Ice** (`oklch(0.82 0.1 240)`): links, selected-section icons and the active nav accent.

### Secondary

- **Glow Blue** (`oklch(0.62 0.19 258)`), **Glow Ice** (`oklch(0.88 0.06 230)`) and **Glow Indigo** (`oklch(0.54 0.18 282)`): the aurora trio that tints the background and the brand gradient. They are artwork colours, not interface colours; do not use them for text or controls.

### Neutral

- **Night Base** (`oklch(0.135 0.032 262)`): the window ground and the page background.
- **Night Chrome** (`oklch(0.15 0.034 262)`): the solid titlebar.
- **Night Panel** (`oklch(0.168 0.036 262)`): cards, sidebar and the composer.
- **Night Popover** (`oklch(0.19 0.038 262)`): menus, dialogs and tooltips.
- **Night Raised** (`oklch(0.208 0.04 262)`): secondary buttons, inputs, hovered rows.
- **Night Lifted** (`oklch(0.258 0.044 262)`): the highest tonal step, for pressed or selected surfaces.
- **Hover Wash** (`oklch(0.25 0.05 262)`, the `--accent` token): the hover and highlighted state of menu items, command rows, ghost and outline buttons, and the composer's drag-over. It is a quiet, accent-tinted step above the popover, and text on it stays Text. It is never a blue fill.
- **Text** (`oklch(0.955 0.003 270)`) and **Text Muted** (`oklch(0.72 0.01 270)`): primary and secondary copy.
- **Hairline** (`oklch(0.85 0.04 250 / 9%)`) and **Field Edge** (`oklch(0.85 0.04 250 / 12%)`): borders and input outlines, both translucent so they pick up the surface beneath.

### Status

- **Danger** (`oklch(0.7 0.17 22)`), **Success** (`oklch(0.74 0.14 160)`), **Warning** (`oklch(0.8 0.14 80)`) and **Caption Close** (`oklch(0.55 0.21 25)`, the window-close hover only).

### Named Rules

**The One Blue Rule.** Console Blue fills the primary action and little else. If two blue fills compete on one screen, one of them is wrong. shadcn's `accent` token is the Hover Wash, not a second blue: hovering a menu must never flood it with the action colour.

**The Preset Parity Rule.** Every accent preset keeps its primary at about Midnight's lightness (L 0.54 in dark, 0.5 in light), with white text at 4.5:1 or better. Hues that drift toward a status colour at that lightness are nudged: Ember sits at hue 55 so its action reads amber-orange rather than danger red, and Forest's primary drops to `oklch(0.52 0.15 155)` because green is too luminous for white text at the shared value.

**The Navy Tint Rule.** Neutrals are never grey: every surface and border carries the accent hue (262) at low chroma. Graphite is the only preset that turns the tint down, and it does so through the same token.

**The Artwork Is Not UI Rule.** The aurora trio colours the background and brand gradient only. Controls and text use the interface colours above.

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

**UI Font:** Segoe UI Variable Text (with Segoe UI Variable, Segoe UI, system-ui, sans-serif)
**Code Font:** Cascadia Code (with Cascadia Mono, Consolas, monospace)

**Character:** The platform's own face, so the app reads as part of Windows 11 rather than a web page inside it. Hierarchy comes from size, weight and tight tracking on small titles, not from a second typeface.

### Hierarchy

- **Thread** (400, 15px, 1.7): conversation text in the main workspace; the size is user-adjustable. Message content is selectable.
- **Body** (400, 14px, 24px): default UI text.
- **Title** (600, 13px / 0.8125rem, -0.015em): the Helios wordmark and compact headings.
- **Label** (500, 12px / 0.75rem, 1.25rem): setting values, captions, window title text; tabular numerals for numeric values.
- **Code** (Cascadia, 11px, -0.025em tracking): tool output, inline and block code, with syntax colours drawn from the same tokens.
- **Small steps:** below the scale above, use the named sizes `text-ui` (13px), `text-caption` (11px) and `text-2xs` (10px) rather than `text-[13px]`-style arbitrary values. They are registered with tailwind-merge in `lib/utils.ts`, which would otherwise drop them next to a text colour.

### Named Rules

**The Platform Face Rule.** Window chrome and UI text stay in the native Windows stack. Do not introduce a brand display typeface.

**The Selectable Content Rule.** Chrome is not selectable; message text, code and inputs always are.

## Layout

A frameless window: a 48px titlebar (44px in the companion) over a body that holds a collapsible conversation sidebar and the thread. The thread column is capped at 50rem and centred, with generous vertical rhythm (line-height 1.7, 1.5rem top padding). Below 960px the sidebar collapses behind a history button and Settings moves into the titlebar.

The companion rests as the **Helios dot**: the small mark in a 32px glass pebble, always on top in a corner of the desktop, moving only when the assistant works and ringed amber when a step waits for approval (red after a failure). Clicking it or pressing the shortcut opens a single launcher-style bar (the mark as a drag handle, "Ask Helios anything…", send), sized natively to the message box; it grows into the chat only after the first message, and Esc shrinks it back to the dot. The chat is one translucent glass surface over the desktop (no aurora, no titlebar bar), with secondary header actions shown on hover or focus and a flat message box whose extra controls surface while it is in use. It is the same system at lower density: a narrower column, the same tokens, and a composer whose extras scroll sideways on one row with a fading edge rather than wrapping into a tall block. Controls follow a 24 / 32 / 36 / 40px height scale, with 4 / 8 / 12px steps inside chrome. Settings is a dedicated view with a left section list and staggered content panels.

## Elevation & Depth

Depth is mostly tonal. Four navy surface steps stack from Night Base to Night Lifted, and the main panes are translucent veils over the animated background. In Midnight the thread pane is a light veil (about 42% opaque, so the rain stays lively where the Calm Column Rule already quiets it), while the sidebar is nearly opaque (about 74%): it is all text, and glyph columns running through conversation titles hurt legibility. Shadows are ambient and rare: they exist for things that genuinely float.

### Shadow Vocabulary

- **Soft** (`0 1px 2px shadow, 0 8px 24px -8px shadow`): the main-window composer.
- **Pop** (`0 2px 4px shadow, 0 16px 40px -12px shadow`): menus, popovers and dialogs. In dark themes the shadow colour is black at 45%.
- **Focus** (`0 0 0 2px ring, 0 0 0 5px ring at 22%`): the one focus treatment: a crisp ring with a soft halo of the same colour. In markup it is the `focus-ring` utility, drawn through Tailwind's ring slot so it composes with shadow utilities; window chrome keeps its inset outline.

### Named Rules

**The Quiet Glow Rule.** Glow belongs to the background and to focus. Resting controls never glow.

**The Transparent Footer Rule.** The thread's sticky footer draws no surface, border or blur; only the composer box itself does. This prevents a visible halo block against the background.

**The Calm Column Rule.** Wherever there is text to read, the background steps back: the GPU rain fades to about a quarter of its strength behind the reading column (marked `data-rain-calm`, feathered at its edges), and the CSS streaks through the middle of the window stay faint. Blur is used only where it has a job: the titlebar and composer soften the moving rain behind their text, and a modal's overlay blurs what it covers.

## Shapes

Gently rounded and consistent. The base radius is 12px, derived into a 6 / 8 / 12 / 18 / 24px scale. Controls use 8px, the composer 16px, sidebar items 10px, and small value badges are pills. Titlebar caption buttons are the one deliberate exception: square and full-height, to match Windows 11. The active conversation and active settings section are a whole tinted row (`--row-active`) with a fine inset accent edge (`--row-active-edge`); hover is a quieter wash (`--row-hover`). One-sided accent bars are not used.

## Components

All controls are compact, native-Windows-feeling and refined: the accent appears on the primary action and on focus, and every state (hover, pressed, selected, disabled, focus-visible) is legible without relying on colour alone.

### Buttons

- **Shape:** gently curved (8px), 36px default height; 24 / 32 / 40px sizes and square icon variants.
- **Primary:** Console Blue fill, white text, 8px × 16px padding; hover drops the fill to 90% opacity.
- **Secondary / Ghost / Outline:** secondary uses Night Raised; ghost is transparent and gains the Hover Wash on hover; outline adds a Field Edge border over the base surface.
- **Pressed:** scales to 0.97 (disabled under reduced motion). **Focus:** the shared ring + halo.

### Inputs / Fields

- **Style:** translucent Night Raised fill, 1px Field Edge, 8px radius, 36px height, shadow-xs.
- **Focus:** border shifts to Focus Ice and the shared ring + halo appears.
- **Error:** Danger border with a faint Danger ring. **Disabled:** 50% opacity, no pointer events.

### Composer (signature)

The message box is the product's centre of gravity: a 16px-radius panel (Night Panel at ~85%, with a light blur so the rain behind it is a soft movement) with 8px internal padding, a faint Hairline border that strengthens on focus-within, the lit top edge, and the Soft shadow in the main window. A drag-over state turns the border dashed with an accent wash. In the companion its action row scrolls sideways instead of wrapping.

### Helios mark

Three round shapes: a sun core, an orbit ring and a companion spark in the ring's gap at the upper right. It is inked in one Midnight blue gradient lit from the top, ice (`oklch(0.9 0.05 232)`) to blue (`oklch(0.64 0.19 256)`) to deep blue (`oklch(0.48 0.2 266)`), so the spark is its brightest point. The fill is flat, with no gloss or hot centre. The light theme starts the gradient at sky blue so the light end stays visible, and the other accent presets recolour the mark through the `--logo-1/2/3` tokens. The app icon puts it on a Night navy tile with one soft blue glow. `src/components/brand/mark-geometry.mjs` is the single source of geometry and colour for the in-app mark, the favicon, the raster icons (`pnpm icons`) and the vector files in `docs/brand/`.

### Titlebar and window captions

A nearly solid Night Chrome bar (86%, blurred) with a 1px divider, the Helios mark, wordmark and centred conversation title. Under the divider runs **the current**: a 1px line that is invisible at rest, carries the moving aurora trio while the assistant thinks, streams or runs a tool, holds Warning amber while it waits for approval, and flashes Success or Danger when a run ends. It follows the real agent state (`data-agent` on the root), the same events the rain answers; under reduced motion it holds still but keeps its colour. Chrome buttons are 32px with 6px radius; hover and pressed use low-alpha foreground washes; pressed-state toggles (Keep on top, open history) use a faint accent tint. Minimise / maximise / close are 46px-wide, full-height, square; close turns Caption Close red on hover. An inactive window dims its text and keyline. Forced-colors mode maps everything to system colours.

### Badges

One pill (`components/ui/badge.tsx`) for labels, counts and states. A label badge is quiet muted text whose tone (`ok`, `warn`, `accent`) colours its text and edge; a state badge leads with a 7px dot whose tone colours the dot only. Only `live` animates (the dot pings) and it means work happening now; a feature that is merely on or available is `ready`, a still green dot.

### Navigation (sidebar)

Conversation rows are 38px tall with 10px radius and 13px text. A "new conversation" button sits above, bordered and Night Base filled. The active row is a tinted row with a fine accent edge. Labels fade and slide out when the sidebar collapses, on the same clock as the width animation.

### Background (signature)

Behind everything, a GPU-rendered layer of falling katakana and digit columns with gentle colour curtains, tinted from the aurora trio. It has depth: a crisp middle layer, a larger defocused near layer that falls faster and bends further, and (when the GPU has headroom) a small dim far layer. Each falling head carries a soft bloom, each glyph slowly swaps to another character, and the trail cools from the head colour toward aurora-3 as it ages. The rain is a current: the field bends on a slow, height-dependent sway and the trail colour drifts from aurora-1 toward aurora-3 across the window. On the light theme the heads take the deep accent and the trail darkens and saturates, so the rain reads as colour rather than grey. It answers only real agent events:

- **Pace:** resting pace when idle, quicker while streaming or running tools, nearly still while waiting for approval, slowed on error.
- **Tint and breath:** each state leans the rain toward its tint (amber for approval, teal for tools, green on completion, red on error); thinking adds a slow breath.
- **Tools:** web search sends sonar rings rippling through the glyphs, reading sweeps a band of light down the window, commands pack the columns denser, image work blooms.
- **Pointer:** columns near the pointer are stirred and glow, then settle.

Its pace is slow on purpose: a glyph swaps character every few seconds, the sway and colour drift take tens of seconds, and the curtains barely move at rest. It is also cheap: the curtains render below full resolution (they are soft gradients) and redraw at 30 Hz at rest, 60 Hz while a tool effect or the pointer is moving them; the rain and the overlay redraw at 60 Hz at full resolution, whatever the display rate. Auto-tuning drops the far rain layer first, then the soft near one. A window nobody has touched for 30 seconds, with the assistant idle, lets the rain settle to about three quarters of its strength over roughly a second and a half, and the first pointer move or agent event brings it back; a preset that turns `--bg-rain` down far enough skips the pass altogether.

It calms behind the reading column (see the Calm Column Rule) and falls back to a CSS scatter of falling light streaks that sway like the rain (`--backdrop-rain` thins them by the same share), or a still backdrop when effects are off or motion is reduced.

### Arrival (signature motion)

The thread's one authored moment: an assistant reply condenses out of the current, settling from a 6px blur and a short fall into sharp text over 560ms on `--ease-flow`; your own message rises in from the composer over 360ms. Under reduced motion both simply appear.

## Do's and Don'ts

### Do:

- **Do** keep panes mostly opaque so text reads first; let the background show at edges and between surfaces.
- **Do** use Console Blue for the primary action only, and the shared focus ring + halo for every focus state.
- **Do** keep window controls familiar, legible and visibly distinct from application actions.
- **Do** keep motion soft and slow, with 120 / 200 / 360 / 560ms durations, the `ease-out` curve for feedback and `ease-flow` for arrivals, and honour reduced motion (durations become 0ms).
- **Do** reserve the flow gradient (`--flow-gradient`) for live work: the run line under the titlebar. Resting UI never carries it.
- **Do** support light and dark themes and forced-colors mode from the same tokens; never hard-code a colour outside `tokens.css`.
- **Do** preserve dragging, resizing, keyboard focus and the user's draft through any visual change.

### Don't:

- **Don't** use busy gradients or oversized branding; keep the Helios mark compact.
- **Don't** add glow, shadow or blur to resting controls, or a surface to the thread's sticky footer.
- **Don't** introduce a display typeface or replace the native Windows stack in chrome.
- **Don't** use Sony/PlayStation names, logos or face-button symbols.
- **Don't** let background artwork sit behind body text at a strength that competes with reading.
- **Don't** express state by colour alone; pair it with shape, position or text.
