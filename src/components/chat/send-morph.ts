/*
 * The send morph, after skecher-ui "AI Chat Box" (CoDesign-Spa27/skecher-ui): the message you send
 * leaves as the composer's own surface and shrinks into its bubble in the thread, carrying the text
 * with it, instead of the bubble simply appearing. assistant-ui renders the message, so instead of a
 * shared layout id the composer arms a snapshot of itself when it sends, and the new user message
 * plays a FLIP from that snapshot with one detached surface (styles/motion-kit.css).
 */

import { cssEase, EASE_FLOW } from "@/components/motion/springs";

interface Snapshot {
  /** The composer shell in screen coordinates, so a window that grows meanwhile still lines up. */
  left: number;
  top: number;
  width: number;
  height: number;
  radius: string;
  background: string;
  text: string;
  at: number;
}

/** Long enough for the runtime to append the message; short enough that nothing else claims it. */
const MAX_AGE_MS = 1200;
const DURATION_MS = 340;
const EASE = cssEase(EASE_FLOW);

let armed: Snapshot | null = null;

/** Compare what was typed with what the bubble renders, whatever the line breaks became. */
const normalize = (text: string) => text.replace(/\s+/g, " ").trim();

const reducedMotion = () =>
  typeof window.matchMedia === "function" &&
  window.matchMedia("(prefers-reduced-motion: reduce)").matches;

/** Called by the composer as it sends: remember where the message leaves from. */
export function armSendMorph(shell: HTMLElement | null, text: string) {
  armed = null;
  if (!shell || !normalize(text) || reducedMotion()) return;
  const rect = shell.getBoundingClientRect();
  if (rect.width === 0 || rect.height === 0) return;
  const style = getComputedStyle(shell);
  armed = {
    left: rect.left + window.screenX,
    top: rect.top + window.screenY,
    width: rect.width,
    height: rect.height,
    radius: style.borderRadius,
    background: style.backgroundColor,
    text,
    at: performance.now(),
  };
}

/** The armed snapshot when `text` is the message it was armed for; consumed either way. */
function take(text: string): Snapshot | null {
  const snapshot = armed;
  if (!snapshot) return null;
  if (performance.now() - snapshot.at > MAX_AGE_MS) {
    armed = null;
    return null;
  }
  if (normalize(snapshot.text) !== normalize(text)) return null;
  armed = null;
  return snapshot;
}

/**
 * Plays the morph into `bubble` if the composer just sent `text`. Returns a cleanup, or null when
 * there is nothing to play (history, another window, reduced motion), so the caller keeps its
 * ordinary arrival.
 */
export function playSendMorph(bubble: HTMLElement, text: string): (() => void) | null {
  const from = take(text);
  if (!from) return null;
  const to = bubble.getBoundingClientRect();
  // Hidden layouts (the companion's one-line bar) have nothing to land on.
  if (to.width === 0 || to.height === 0 || typeof bubble.animate !== "function") return null;

  const target = getComputedStyle(bubble);
  const left = from.left - window.screenX;
  const top = from.top - window.screenY;

  const ghost = document.createElement("div");
  ghost.className = "send-morph";
  ghost.setAttribute("aria-hidden", "true");
  ghost.style.padding = target.padding;
  ghost.style.fontSize = target.fontSize;
  ghost.style.lineHeight = target.lineHeight;
  const words = document.createElement("span");
  words.className = "send-morph__text";
  words.textContent = from.text.trim();
  ghost.append(words);
  document.body.append(ghost);

  // Keep the ordinary arrival suppressed after the bubble becomes visible again.
  const row = bubble.closest<HTMLElement>('[data-slot="aui_user-message-root"]');
  if (row) row.dataset.morphed = "true";
  bubble.dataset.morphing = "true";
  const frames: Keyframe[] = [
    {
      left: `${left}px`,
      top: `${top}px`,
      width: `${from.width}px`,
      height: `${from.height}px`,
      borderRadius: from.radius,
      backgroundColor: from.background,
    },
    {
      left: `${to.left}px`,
      top: `${to.top}px`,
      width: `${to.width}px`,
      height: `${to.height}px`,
      borderRadius: target.borderRadius,
      backgroundColor: target.backgroundColor,
    },
  ];
  const surface = ghost.animate(frames, { duration: DURATION_MS, easing: EASE, fill: "both" });
  const wash = words.animate([{ opacity: 0.55 }, { opacity: 1 }], {
    duration: DURATION_MS * 0.6,
    easing: "ease-out",
    fill: "both",
  });

  let done = false;
  const finish = () => {
    if (done) return;
    done = true;
    delete bubble.dataset.morphing;
    ghost.remove();
  };
  surface.finished.then(finish, finish);
  return () => {
    surface.cancel();
    wash.cancel();
    finish();
  };
}
