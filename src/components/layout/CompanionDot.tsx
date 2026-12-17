import { useEffect, useRef } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

import { CameraIcon } from "@phosphor-icons/react/dist/csr/Camera";
import { CaretDownIcon } from "@phosphor-icons/react/dist/csr/CaretDown";
import { ClockCounterClockwiseIcon } from "@phosphor-icons/react/dist/csr/ClockCounterClockwise";
import { NotePencilIcon } from "@phosphor-icons/react/dist/csr/NotePencil";
import { WarningCircleIcon } from "@phosphor-icons/react/dist/csr/WarningCircle";
import { OPEN_RECENT_CHATS } from "./use-companion-bar";
import { Button } from "@/components/ui/button";
import { OPEN_SNAPSHOT, SNAPSHOT_SHORTCUT } from "@/features/snapshot/SnapshotHost";
import { useAgentVisual } from "@/graphics/agent-state";
import { notify } from "@/features/notices/notice-store";
import { useSettings } from "@/features/settings/settings-store";
import { api, errorMessage } from "@/lib/tauri";

// Leave room for rounding on fractional scale displays. A composer is at least 320px wide.
const DOCKED_QUERY = "(max-width: 180px) and (max-height: 96px)";

/** Clip from the previous native bounds, including when a one-line question becomes a thread. */
function useGrowOrigin() {
  useEffect(() => {
    if (typeof window.matchMedia !== "function") return;
    const query = window.matchMedia(DOCKED_QUERY);
    const root = document.documentElement;
    let previous: DOMRect | undefined;
    const measure = () => {
      previous = new DOMRect(window.screenX, window.screenY, window.innerWidth, window.innerHeight);
    };
    const resize = () => {
      const from = previous;
      measure();
      if (query.matches) {
        root.dataset.companionDocked = "true";
        delete root.dataset.companionOpening;
        return;
      }
      const docked = root.dataset.companionDocked === "true";
      delete root.dataset.companionDocked;
      if (!from) return;
      // Ignore ordinary manual resizing and line wrapping in a draft.
      if (!docked && !(from.height <= 320 && window.innerHeight >= 360)) return;
      const left = Math.max(0, Math.min(from.x - window.screenX, window.innerWidth - from.width));
      const top = Math.max(0, Math.min(from.y - window.screenY, window.innerHeight - from.height));
      const right = Math.max(0, window.innerWidth - left - from.width);
      const bottom = Math.max(0, window.innerHeight - top - from.height);
      root.style.setProperty("--opening-inset", `${top}px ${right}px ${bottom}px ${left}px`);
      root.dataset.companionOpening = docked ? "pill" : "bar";
    };
    resize();
    window.addEventListener("resize", resize);
    window.addEventListener("pointerdown", measure, true);
    window.addEventListener("keydown", measure, true);
    return () => {
      window.removeEventListener("resize", resize);
      window.removeEventListener("pointerdown", measure, true);
      window.removeEventListener("keydown", measure, true);
      delete root.dataset.companionDocked;
      delete root.dataset.companionOpening;
      root.style.removeProperty("--opening-inset");
    };
  }, []);
}

/**
 * The pill: four icons in a 144px capsule. Like skecher-ui's "Expandable Mobile Nav"
 * (CoDesign-Spa27/skecher-ui), the one under the pointer or keyboard widens and its label rises
 * out of a blur while the others make room (styles in index.css).
 */
export function CompanionDot() {
  const { shortcut } = useSettings();
  const agent = useAgentVisual();
  const attention =
    agent === "awaiting-approval" ? "Waiting for you" : agent === "error" ? "Run failed" : null;
  const press = useRef<{ x: number; y: number; dragged: boolean } | null>(null);
  useGrowOrigin();

  const activate = async (action: "chat" | "recent" | "snap" | "hide") => {
    try {
      if (action === "hide") return await api.hidePill();
      await api.showCompanion();
      if (action === "recent") window.dispatchEvent(new Event(OPEN_RECENT_CHATS));
      if (action === "snap") window.dispatchEvent(new Event(OPEN_SNAPSHOT));
    } catch (error) {
      notify("error", errorMessage(error));
    }
  };

  return (
    <div
      className="companion-dot"
      role="group"
      aria-label="Helios companion"
      onPointerDown={(event) => {
        if (event.button !== 0) return;
        press.current = { x: event.screenX, y: event.screenY, dragged: false };
      }}
      onPointerMove={(event) => {
        const start = press.current;
        if (!start || start.dragged || (event.buttons & 1) === 0) return;
        if (Math.hypot(event.screenX - start.x, event.screenY - start.y) < 3) return;
        start.dragged = true;
        void getCurrentWindow()
          .startDragging()
          .catch(() => {
            if (press.current === start) press.current = null;
          });
      }}
      onClickCapture={(event) => {
        if (event.detail && press.current?.dragged) event.stopPropagation();
        press.current = null;
      }}
    >
      <Button
        type="button"
        variant="ghost"
        size="sm"
        className="focus-ring h-full min-w-0 flex-1 gap-0 rounded-full px-0 py-0 has-[>svg]:px-0 active:scale-100 hover:bg-transparent hover:text-inherit dark:hover:bg-transparent"
        aria-label={attention ? `Open chat · ${attention}` : "Open chat"}
        title={`Open chat (${shortcut}) · Drag to move`}
        onClick={() => void activate("chat")}
      >
        {attention ? <WarningCircleIcon weight="fill" /> : <NotePencilIcon />}
        <span className="companion-dot__label" aria-hidden>
          {attention ? "Open" : "Chat"}
        </span>
      </Button>
      <Button
        type="button"
        variant="ghost"
        size="sm"
        className="focus-ring h-full min-w-0 flex-1 gap-0 rounded-full px-0 py-0 has-[>svg]:px-0 active:scale-100 hover:bg-transparent hover:text-inherit dark:hover:bg-transparent"
        aria-label="Recent chats"
        title="Recent chats"
        onClick={() => void activate("recent")}
      >
        <ClockCounterClockwiseIcon />
        <span className="companion-dot__label" aria-hidden>
          Recent
        </span>
      </Button>
      <Button
        type="button"
        variant="ghost"
        size="sm"
        className="focus-ring h-full min-w-0 flex-1 gap-0 rounded-full px-0 py-0 has-[>svg]:px-0 active:scale-100 hover:bg-transparent hover:text-inherit dark:hover:bg-transparent"
        aria-label="Snapshot"
        title={`Capture the screen into the chat (${SNAPSHOT_SHORTCUT})`}
        onClick={() => void activate("snap")}
      >
        <CameraIcon />
        <span className="companion-dot__label" aria-hidden>
          Snap
        </span>
      </Button>
      <Button
        type="button"
        variant="ghost"
        size="sm"
        className="focus-ring h-full min-w-0 flex-1 gap-0 rounded-full px-0 py-0 has-[>svg]:px-0 active:scale-100 hover:bg-transparent hover:text-inherit dark:hover:bg-transparent"
        aria-label="Hide pill"
        title={`Hide until you press ${shortcut}`}
        onClick={() => void activate("hide")}
      >
        <CaretDownIcon />
        <span className="companion-dot__label" aria-hidden>
          Hide
        </span>
      </Button>
      <span className="sr-only" role="status">
        {attention}
      </span>
    </div>
  );
}
