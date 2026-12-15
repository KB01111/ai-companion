// Motion constants shared by the components adapted from beUI
// (https://beui.dev, MIT, github.com/starc007/ui-components). Kept in one place
// so the rail, tree, dot and panels move on the same family of curves.

// The curves and durations mirror the CSS tokens in styles/tokens.css, so motion driven from
// JS and from CSS moves alike. Change them together.

/** `--ease-flow`: fast start, long settle. Entrances and small fades. */
export const EASE_FLOW = [0.16, 1, 0.3, 1] as const;

/** `--ease-out`: the everyday deceleration for state changes. */
export const EASE_OUT = [0.22, 1, 0.36, 1] as const;

/** `--duration-fast`, `--duration-base` and `--duration-slow`, in seconds. */
export const DURATION = { fast: 0.12, base: 0.18, slow: 0.26 } as const;

/** A cubic-bezier() string for the Web Animations API and inline styles. */
export const cssEase = (curve: readonly number[]) => `cubic-bezier(${curve.join(", ")})`;

/** Shared-layout glides: indicators and cards moving between positions. */
export const SPRING_LAYOUT = { type: "spring", stiffness: 360, damping: 32, mass: 0.6 } as const;

/** Content swaps: an icon or caret trading states inside a control. */
export const SPRING_SWAP = { type: "spring", stiffness: 460, damping: 30, mass: 0.55 } as const;

/** A panel opening with weight: one soft overshoot, then rest. */
export const SPRING_OPEN = { type: "spring", duration: 0.58, bounce: 0.32 } as const;

/** Closing is quicker and never overshoots, so nothing pokes out of a shut panel. */
export const SPRING_CLOSE = { type: "spring", duration: 0.36, bounce: 0 } as const;

/** No movement: what every transition becomes under reduced motion. */
export const INSTANT = { duration: 0 } as const;
