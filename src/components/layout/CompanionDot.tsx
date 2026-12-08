import { useEffect, useRef } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

import { Logo } from "@/components/brand/Logo";
import { useSettings } from "@/features/settings/settings-store";
import { api } from "@/lib/tauri";

/** The docked companion is a square this small; CSS shows the dot (and hides the chat) below it. */
export const DOCKED_QUERY = "(max-width: 96px) and (max-height: 96px)";

/** A press that travels further than this (CSS px) moves the dot instead of opening the chat. */
const DRAG_SLOP = 3;

/**
 * Where the chat should appear to grow from: the dot's screen centre, measured while docked and
 * applied (as `--grow-x/--grow-y` on the root) when the window opens into the chat.
 */
function useGrowOrigin() {
  useEffect(() => {
    if (typeof window.matchMedia !== "function") return;
    const query = window.matchMedia(DOCKED_QUERY);
    const root = document.documentElement;
    let dot: { x: number; y: number } | null = null;
    let frame = 0;
    const measure = () => {
      dot = {
        x: window.screenX + window.innerWidth / 2,
        y: window.screenY + window.innerHeight / 2,
      };
    };
    const onChange = () => {
      cancelAnimationFrame(frame);
      if (query.matches) {
        root.dataset.companionDocked = "true";
        delete root.dataset.companionOpening;
        // The native move lands after the resize; read the position once it has settled.
        frame = requestAnimationFrame(measure);
        return;
      }
      delete root.dataset.companionDocked;
      if (!dot) return;
      const from = dot;
      frame = requestAnimationFrame(() => {
        root.style.setProperty("--grow-x", `${Math.round(from.x - window.screenX)}px`);
        root.style.setProperty("--grow-y", `${Math.round(from.y - window.screenY)}px`);
        root.dataset.companionOpening = "true";
      });
    };
    onChange();
    query.addEventListener("change", onChange);
    window.addEventListener("pointerdown", measure, { capture: true });
    return () => {
      cancelAnimationFrame(frame);
      query.removeEventListener("change", onChange);
      window.removeEventListener("pointerdown", measure, { capture: true });
      delete root.dataset.companionDocked;
      delete root.dataset.companionOpening;
    };
  }, []);
}

/**
 * Helios at rest: the mark in a small glass pebble that stays on top of the desktop while the
 * chat is closed. Clicking it (or the shortcut) opens the chat; dragging it moves it. It mirrors
 * the agent through the mark's own motion and turns amber while a step waits for approval.
 */
export function CompanionDot() {
  const { shortcut } = useSettings();
  const press = useRef<{ x: number; y: number; dragged: boolean } | null>(null);
  useGrowOrigin();

  const open = () => void api.showCompanion();

  return (
    <div className="companion-dot">
      <button
        type="button"
        className="companion-dot__pebble focus-ring"
        aria-label={`Open Helios (${shortcut})`}
        title={`Helios · ${shortcut}`}
        onPointerDown={(event) => {
          if (event.button !== 0) return;
          press.current = { x: event.screenX, y: event.screenY, dragged: false };
        }}
        onPointerMove={(event) => {
          const start = press.current;
          if (!start || start.dragged || (event.buttons & 1) === 0) return;
          if (Math.hypot(event.screenX - start.x, event.screenY - start.y) < DRAG_SLOP) return;
          start.dragged = true;
          void getCurrentWindow()
            .startDragging()
            .catch(() => {
              // The drag never started, so this press is a click: let it open the chat.
              if (press.current === start) press.current = null;
            });
        }}
        onClick={() => {
          const dragged = press.current?.dragged ?? false;
          press.current = null;
          if (!dragged) open();
        }}
      >
        <Logo variant="small" className="companion-dot__mark" />
      </button>
    </div>
  );
}
