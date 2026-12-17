import { useAui } from "@assistant-ui/react";
import {
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent,
  useEffect,
  useRef,
  useState,
} from "react";
import type { AssetRef } from "@/bindings";
import { Button } from "@/components/ui/button";
import { notify } from "@/features/notices/notice-store";
import { api, errorMessage } from "@/lib/tauri";
import { assetAttachment } from "@/runtime/asset-attachments";
import { cropToPng, normalizeRect, readAssetBytes, type Rect, toImagePixels } from "./capture";

/** Smaller than this, a drag was a click. */
const MIN_SIDE = 8;

/**
 * Selected Portion: the screen is frozen in a fresh capture, and you drag a rectangle over it.
 * Only the cropped part is attached. The full capture stays in this chat's stored files, the way
 * every imported attachment does, but it is not attached to the message.
 */
export function PortionPicker({ asset, onDone }: { asset: AssetRef; onDone: () => void }) {
  const aui = useAui();
  const [url, setUrl] = useState<string | null>(null);
  const [rect, setRect] = useState<Rect | null>(null);
  const [working, setWorking] = useState(false);
  const image = useRef<HTMLImageElement>(null);
  const drag = useRef<{ x: number; y: number } | null>(null);
  const dialog = useRef<HTMLDivElement>(null);
  const open = useRef(true);

  useEffect(() => {
    // StrictMode replays the cleanup, so mark the picker open again on every setup.
    open.current = true;
    return () => {
      open.current = false;
    };
  }, []);

  useEffect(() => {
    let alive = true;
    let made: string | null = null;
    readAssetBytes(asset)
      .then((bytes) => {
        if (!alive) return;
        made = URL.createObjectURL(new Blob([bytes], { type: asset.mime || "image/png" }));
        setUrl(made);
      })
      .catch((error) => {
        notify("error", errorMessage(error));
        onDone();
      });
    return () => {
      alive = false;
      if (made) URL.revokeObjectURL(made);
    };
  }, [asset, onDone]);

  useEffect(() => {
    const root = dialog.current;
    root?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.defaultPrevented) {
        event.preventDefault();
        event.stopPropagation();
        onDone();
      }
    };
    // Keep focus inside the picker: the thread behind it must not be reachable while it is open.
    const onFocusIn = (event: FocusEvent) => {
      if (root && event.target instanceof Node && !root.contains(event.target)) root.focus();
    };
    window.addEventListener("keydown", onKey, true);
    document.addEventListener("focusin", onFocusIn);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      document.removeEventListener("focusin", onFocusIn);
    };
  }, [onDone]);

  const point = (event: PointerEvent) => {
    const box = image.current?.getBoundingClientRect();
    return box ? { x: event.clientX - box.left, y: event.clientY - box.top } : { x: 0, y: 0 };
  };
  const bounds = () => {
    const box = image.current?.getBoundingClientRect();
    return { width: box?.width ?? 0, height: box?.height ?? 0 };
  };

  const attach = async (whole: boolean) => {
    const img = image.current;
    if (!img || working) return;
    setWorking(true);
    try {
      if (aui.threadListItem().getState().remoteId !== asset.conversationId)
        throw new Error("The conversation changed. Capture again in the intended conversation.");
      if (whole || !rect) {
        await aui.composer().addAttachment(assetAttachment(asset));
      } else {
        const pixels = toImagePixels(rect, bounds(), {
          width: img.naturalWidth,
          height: img.naturalHeight,
        });
        const png = await cropToPng(img, pixels);
        if (!open.current) return;
        const cropped = await api.importAssetBytes(
          asset.conversationId,
          "Screenshot portion.png",
          Array.from(png),
        );
        // Cancel or Escape during the import means the user no longer wants it attached.
        if (!open.current) return;
        await aui.composer().addAttachment(assetAttachment(cropped));
      }
      if (open.current) onDone();
    } catch (error) {
      if (!open.current) return;
      notify("error", errorMessage(error));
      setWorking(false);
    }
  };

  // Arrow keys on the canvas make and move the rectangle; Shift resizes it.
  const nudge = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    const step = event.altKey ? 1 : 10;
    const dx = event.key === "ArrowRight" ? step : event.key === "ArrowLeft" ? -step : 0;
    const dy = event.key === "ArrowDown" ? step : event.key === "ArrowUp" ? -step : 0;
    if (!dx && !dy) return;
    event.preventDefault();
    const box = bounds();
    setRect((current) => {
      const base = current ?? {
        x: box.width / 4,
        y: box.height / 4,
        width: box.width / 2,
        height: box.height / 2,
      };
      if (event.shiftKey) {
        const width = Math.min(Math.max(MIN_SIDE, base.width + dx), box.width - base.x);
        const height = Math.min(Math.max(MIN_SIDE, base.height + dy), box.height - base.y);
        return { ...base, width, height };
      }
      const x = Math.min(Math.max(0, base.x + dx), box.width - base.width);
      const y = Math.min(Math.max(0, base.y + dy), box.height - base.height);
      return { ...base, x, y };
    });
  };

  const usable = !!rect && rect.width >= MIN_SIDE && rect.height >= MIN_SIDE;

  return (
    <div
      ref={dialog}
      role="dialog"
      aria-modal="true"
      aria-label="Select a portion of the screen"
      tabIndex={-1}
      className="portion-picker"
      onKeyDown={(event) => {
        const onSurface =
          event.target === event.currentTarget ||
          (event.target instanceof HTMLElement && event.target.dataset.slot === "portion-canvas");
        if (event.key === "Enter" && usable && onSurface) {
          event.preventDefault();
          void attach(false);
        }
      }}
    >
      <p className="portion-picker__hint" id="portion-hint">
        Drag over the screenshot to choose what to attach, or focus it and use the arrow keys.
      </p>
      <div className="portion-picker__stage">
        {url && (
          <div
            className="portion-picker__canvas"
            data-slot="portion-canvas"
            role="group"
            tabIndex={0}
            aria-label="Selection area. Arrow keys move the selection, Shift with arrows resizes it, Enter attaches it."
            onKeyDown={nudge}
            onPointerDown={(event) => {
              if (event.button !== 0) return;
              event.currentTarget.setPointerCapture(event.pointerId);
              drag.current = point(event);
              setRect(null);
            }}
            onPointerMove={(event) => {
              if (!drag.current) return;
              setRect(normalizeRect(drag.current, point(event), bounds()));
            }}
            onPointerUp={() => {
              drag.current = null;
            }}
          >
            <img
              ref={image}
              src={url}
              alt="Frozen screenshot"
              aria-describedby="portion-hint"
              draggable={false}
            />
            {rect && (
              <span
                aria-hidden
                className="portion-picker__selection"
                style={{
                  left: rect.x,
                  top: rect.y,
                  width: rect.width,
                  height: rect.height,
                }}
              />
            )}
          </div>
        )}
      </div>
      <div className="portion-picker__actions">
        <Button variant="ghost" size="sm" onClick={onDone}>
          Cancel
        </Button>
        <Button
          variant="outline"
          size="sm"
          disabled={!url || working}
          onClick={() => void attach(true)}
        >
          Whole screen
        </Button>
        <Button size="sm" disabled={!usable || working} onClick={() => void attach(false)}>
          Attach selection
        </Button>
      </div>
    </div>
  );
}
