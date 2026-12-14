import { useAui } from "@assistant-ui/react";
import {
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import type { AssetRef } from "@/bindings";
import { notify } from "@/features/notices/notice-store";
import { api, errorMessage } from "@/lib/tauri";
import { assetAttachment } from "@/runtime/asset-attachments";
import { resolveThreadOwner } from "@/runtime/thread-owner";
import { morphText } from "./text-morph";

/*
 * The Snapshot Toolbar from the transitions.dev Community
 * (https://transitions.dev/studio.html?id=clE2LSYT73E), rebuilt in React on Helios tokens with
 * its motion kept: the sliding mode pill, the Options menu growing from its trigger, the
 * Snap → Snapped! letter morph with its icon swap, the tooltip that travels between modes, and
 * the reduced-motion fallback (styles in snapshot.css). Icons are Heroicons (MIT, Tailwind Labs)
 * and the toolbar's own glyphs.
 */

type SnapshotMode = "screen" | "portion";

const MODES: { id: SnapshotMode; label: string; icon: ReactNode }[] = [
  {
    id: "screen",
    label: "Entire Screen",
    icon: (
      <svg
        width="20"
        height="20"
        viewBox="0 0 20 20"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
        strokeLinejoin="round"
        aria-hidden
      >
        <rect x="2.5" y="3" width="15" height="10.5" rx="2.5" />
        <path d="M7.5 16.5h5" />
      </svg>
    ),
  },
  {
    id: "portion",
    label: "Selected Portion",
    icon: (
      <svg
        width="20"
        height="20"
        viewBox="0 0 20 20"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
        strokeLinejoin="round"
        strokeDasharray="0.1 3"
        aria-hidden
      >
        <rect x="3" y="4.5" width="14" height="11" rx="2.5" />
      </svg>
    ),
  },
];

type Option = "timer" | "thumbnail";
const OPTIONS: { id: Option; label: string; icon: ReactNode }[] = [
  {
    id: "timer",
    label: "3s timer",
    icon: <path d="M12 6v6h4.5m4.5 0a9 9 0 1 1-18 0 9 9 0 0 1 18 0Z" />,
  },
  {
    id: "thumbnail",
    label: "Thumbnail",
    icon: (
      <path d="m2.25 15.75 5.159-5.159a2.25 2.25 0 0 1 3.182 0l5.159 5.159m-1.5-1.5 1.409-1.409a2.25 2.25 0 0 1 3.182 0l2.909 2.909m-18 3.75h16.5a1.5 1.5 0 0 0 1.5-1.5V6a1.5 1.5 0 0 0-1.5-1.5H3.75A1.5 1.5 0 0 0 2.25 6v12a1.5 1.5 0 0 0 1.5 1.5Zm10.5-11.25h.008v.008h-.008V8.25Zm.375 0a.375.375 0 1 1-.75 0 .375.375 0 0 1 .75 0Z" />
    ),
  },
];

const CHECK = <path d="M5.25 12.7033 9.40385 17.37 18.75 6.87" />;
const SNAPPED_FOR = 1600;

const ms = (name: string) =>
  parseFloat(getComputedStyle(document.documentElement).getPropertyValue(name)) || 0;
const nextFrame = () => new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
const wait = (time: number) => new Promise<void>((resolve) => window.setTimeout(resolve, time));

/** Choices survive closing the toolbar, so the next Snap works the way the last one did. */
const remembered: { mode: SnapshotMode; options: Record<Option, boolean> } = {
  mode: "screen",
  options: { timer: false, thumbnail: true },
};

export function SnapshotToolbar({
  onClose,
  onPortion,
}: {
  onClose: () => void;
  /** Hand a fresh full-screen capture to the portion picker. */
  onPortion: (asset: AssetRef) => void;
}) {
  const aui = useAui();
  const [mode, setMode] = useState<SnapshotMode>(remembered.mode);
  const [options, setOptions] = useState(remembered.options);
  const [menu, setMenu] = useState<"closed" | "open" | "closing">("closed");
  const [capturing, setCapturing] = useState(false);
  const [snapped, setSnapped] = useState(false);
  const [thumb, setThumb] = useState<string | null>(null);
  const busy = useRef(false);
  const modes = useRef<HTMLDivElement>(null);
  const pill = useRef<HTMLSpanElement>(null);
  const label = useRef<HTMLSpanElement>(null);
  const opt = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const tip = useRef<HTMLSpanElement>(null);
  const tipText = useRef<HTMLSpanElement>(null);
  const group = useRef<HTMLSpanElement>(null);
  const alive = useRef(true);

  useEffect(() => {
    remembered.mode = mode;
    remembered.options = options;
  }, [mode, options]);

  useEffect(() => {
    // StrictMode replays the cleanup, so mark the toolbar alive again on every setup.
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);
  useEffect(() => () => void (thumb && URL.revokeObjectURL(thumb)), [thumb]);

  // The pill sits under the chosen mode; the first placement does not animate.
  const placed = useRef(false);
  useLayoutEffect(() => {
    const host = modes.current;
    const tab = host?.querySelector<HTMLElement>('[aria-selected="true"]');
    const node = pill.current;
    if (!tab || !node) return;
    const move = (animate: boolean) => {
      const previous = node.style.transition;
      if (!animate) node.style.transition = "none";
      node.style.transform = `translateX(${tab.offsetLeft}px)`;
      node.style.width = `${tab.offsetWidth}px`;
      if (!animate) {
        void node.offsetWidth;
        node.style.transition = previous;
      }
    };
    move(placed.current);
    placed.current = true;
    const onResize = () => move(false);
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, [mode]);

  useLayoutEffect(() => {
    if (label.current && !label.current.dataset.text) {
      label.current.textContent = "Snap";
      label.current.dataset.text = "Snap";
    }
  }, []);

  const closeMenu = useCallback((refocus = false) => {
    setMenu((state) => (state === "open" ? "closing" : state));
    if (refocus) opt.current?.focus();
  }, []);

  useEffect(() => {
    if (menu !== "closing") return;
    const timer = window.setTimeout(() => setMenu("closed"), ms("--dropdown-close-dur") || 150);
    return () => window.clearTimeout(timer);
  }, [menu]);

  useEffect(() => {
    if (menu !== "open") return;
    menuRef.current?.querySelector<HTMLElement>('[role="menuitemcheckbox"]')?.focus();
    const outside = (event: PointerEvent) => {
      const target = event.target as Node;
      if (!menuRef.current?.contains(target) && !opt.current?.contains(target)) closeMenu();
    };
    document.addEventListener("pointerdown", outside, true);
    return () => document.removeEventListener("pointerdown", outside, true);
  }, [closeMenu, menu]);

  // Escape closes the menu first, then the toolbar. Handled here so the companion does not hide.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      event.preventDefault();
      event.stopPropagation();
      if (menu === "open") closeMenu(true);
      else if (!busy.current) onClose();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [closeMenu, menu, onClose]);

  const placeTip = (trigger: HTMLElement) => {
    const node = tip.current;
    const text = tipText.current;
    const host = group.current;
    if (!node || !text || !host) return;
    const showing = node.dataset.show === "true";
    text.textContent = trigger.dataset.tooltip ?? "";
    const style = getComputedStyle(node);
    const width = Math.ceil(
      text.scrollWidth + parseFloat(style.paddingLeft) + parseFloat(style.paddingRight),
    );
    const g = host.getBoundingClientRect();
    const r = trigger.getBoundingClientRect();
    const x = r.left - g.left + r.width / 2 - width / 2;
    if (!showing) {
      node.style.transition = "none";
      node.style.width = `${width}px`;
      node.style.setProperty("--tt-x", `${x}px`);
      void node.offsetWidth;
      node.style.transition = "";
    } else {
      node.style.width = `${width}px`;
      node.style.setProperty("--tt-x", `${x}px`);
    }
    node.dataset.show = "true";
  };
  const hideTip = () => {
    if (tip.current) tip.current.dataset.show = "false";
  };

  const onModeKey = (event: ReactKeyboardEvent<HTMLButtonElement>, index: number) => {
    const step = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
    if (!step) return;
    event.preventDefault();
    const next = MODES[(index + step + MODES.length) % MODES.length];
    if (!next) return;
    setMode(next.id);
    modes.current?.querySelector<HTMLElement>(`[data-mode="${next.id}"]`)?.focus();
  };

  const onMenuKey = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    const items = [
      ...(menuRef.current?.querySelectorAll<HTMLElement>('[role="menuitemcheckbox"]') ?? []),
    ];
    const index = items.indexOf(document.activeElement as HTMLElement);
    const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
    if (step) {
      event.preventDefault();
      items[(index + step + items.length) % items.length]?.focus();
    } else if (event.key === "Tab") {
      closeMenu();
    }
  };

  const snap = async () => {
    closeMenu();
    if (busy.current) return;
    busy.current = true;
    const text = label.current;
    try {
      if (options.timer && text) {
        for (const count of ["3", "2", "1"]) {
          morphText(text, count);
          await wait(1000);
          if (!alive.current) return;
        }
      }
      // The toolbar steps out of the picture: hidden at once, then two frames for the compositor.
      setCapturing(true);
      await nextFrame();
      await nextFrame();
      await wait(60);
      const conversation = await resolveThreadOwner(aui);
      const asset = await api.captureScreenshot(conversation);
      if (!alive.current) return;
      setCapturing(false);
      if (aui.threadListItem().getState().remoteId !== conversation)
        throw new Error(
          "The conversation changed during capture. Capture again in the intended conversation.",
        );
      if (mode === "portion") {
        busy.current = false;
        onPortion(asset);
        return;
      }
      await aui.composer().addAttachment(assetAttachment(asset));
      if (options.thumbnail) {
        void api
          .readAssetPreview(asset.conversationId, asset.id)
          .then((bytes) => {
            if (alive.current)
              setThumb(
                URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: "image/png" })),
              );
          })
          .catch(() => undefined);
      }
      setSnapped(true);
      if (text) morphText(text, "Snapped!");
      await wait(SNAPPED_FOR);
      if (!alive.current) return;
      setSnapped(false);
      const back = text ? morphText(text, "Snap") : 0;
      await wait(Math.max(back, ms("--icon-swap-dur")) + 40);
      if (alive.current) onClose();
    } catch (error) {
      if (!alive.current) return;
      setCapturing(false);
      if (text) morphText(text, "Snap");
      notify("error", errorMessage(error));
    } finally {
      busy.current = false;
    }
  };

  return (
    <div
      role="dialog"
      aria-label="Snapshot"
      className="snapshot-wrap"
      data-capturing={capturing || undefined}
    >
      {thumb && <img className="snapshot-thumb" src={thumb} alt="" aria-hidden draggable={false} />}
      <button type="button" className="snap-close" aria-label="Close snapshot" onClick={onClose}>
        <svg
          width="18"
          height="18"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeLinecap="round"
          strokeLinejoin="round"
          strokeWidth="1.8"
          aria-hidden
        >
          <path d="M6 18 18 6M6 6l12 12" />
        </svg>
      </button>
      <div className="snap-bar">
        <span className="t-tt-group" ref={group} onPointerLeave={hideTip}>
          <div className="snap-modes" role="tablist" aria-label="Capture mode" ref={modes}>
            <span className="t-tabs-pill" aria-hidden ref={pill} />
            {MODES.map((item, index) => (
              <button
                key={item.id}
                type="button"
                role="tab"
                data-mode={item.id}
                data-tooltip={item.label}
                aria-label={item.label}
                aria-selected={mode === item.id}
                tabIndex={mode === item.id ? 0 : -1}
                className="snap-mode t-tab"
                onClick={() => setMode(item.id)}
                onKeyDown={(event) => onModeKey(event, index)}
                onPointerEnter={(event) => placeTip(event.currentTarget)}
                onFocus={(event) => placeTip(event.currentTarget)}
                onBlur={hideTip}
              >
                {item.icon}
              </button>
            ))}
          </div>
          <span className="t-tt" ref={tip} aria-hidden data-show="false">
            <span className="t-tt-text" ref={tipText} />
          </span>
        </span>
        <span className="snap-sep" aria-hidden />
        <div className="snap-opt-wrap">
          <button
            ref={opt}
            type="button"
            className="snap-opt"
            aria-haspopup="menu"
            aria-expanded={menu === "open"}
            onClick={() => (menu === "open" ? closeMenu() : setMenu("open"))}
          >
            <span>Options</span>
            <svg
              className="snap-opt-chev"
              width="16"
              height="16"
              viewBox="0 0 16 16"
              fill="currentColor"
              aria-hidden
            >
              <path d="M4.46967 6.46967C4.76256 6.17678 5.23744 6.17678 5.53033 6.46967L8 8.93934L10.4697 6.46967C10.7626 6.17678 11.2374 6.17678 11.5303 6.46967C11.8232 6.76256 11.8232 7.23744 11.5303 7.53033L8.53033 10.5303C8.23744 10.8232 7.76256 10.8232 7.46967 10.5303L4.46967 7.53033C4.17678 7.23744 4.17678 6.76256 4.46967 6.46967Z" />
            </svg>
          </button>
          <div
            ref={menuRef}
            role="menu"
            aria-label="Snapshot options"
            className="t-dropdown snap-menu"
            data-origin="bottom-center"
            data-state={menu}
            inert={menu !== "open"}
            onKeyDown={onMenuKey}
          >
            {OPTIONS.map((item) => (
              <button
                key={item.id}
                type="button"
                role="menuitemcheckbox"
                aria-checked={options[item.id]}
                className="snap-item"
                onClick={() =>
                  setOptions((current) => ({ ...current, [item.id]: !current[item.id] }))
                }
              >
                <span className="snap-item-ic" aria-hidden>
                  <svg
                    width="16"
                    height="16"
                    viewBox="0 0 24 24"
                    fill="none"
                    stroke="currentColor"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                    strokeWidth="2.25"
                  >
                    {item.icon}
                  </svg>
                </span>
                <span className="snap-item-label">{item.label}</span>
                <svg
                  className="snap-item-check"
                  width="16"
                  height="16"
                  viewBox="0 0 24 24"
                  fill="none"
                  stroke="currentColor"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                  strokeWidth="3"
                  aria-hidden
                >
                  {CHECK}
                </svg>
              </button>
            ))}
          </div>
        </div>
        <button
          type="button"
          className="snap-cap"
          data-snapped={snapped || undefined}
          onClick={() => void snap()}
        >
          <span className="t-icon-swap" data-state={snapped ? "b" : "a"} aria-hidden>
            <span className="t-icon" data-icon="a">
              <svg
                width="20"
                height="20"
                viewBox="0 0 20 20"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.5"
                strokeLinecap="round"
                strokeLinejoin="round"
              >
                <path d="M3 7V6a3 3 0 0 1 3-3h1M13 3h1a3 3 0 0 1 3 3v1M17 13v1a3 3 0 0 1-3 3h-1M7 17H6a3 3 0 0 1-3-3v-1" />
                <rect
                  x="6.5"
                  y="6.5"
                  width="7"
                  height="7"
                  rx="2"
                  fill="currentColor"
                  fillOpacity=".3"
                  stroke="none"
                />
              </svg>
            </span>
            <span className="t-icon" data-icon="b">
              <svg
                width="20"
                height="20"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeLinecap="round"
                strokeLinejoin="round"
                strokeWidth="2.4"
              >
                {CHECK}
              </svg>
            </span>
          </span>
          <span className="t-morph" aria-live="polite" ref={label} />
        </button>
      </div>
    </div>
  );
}
