import { useAui } from "@assistant-ui/react";
import { type PointerEvent, useEffect, useRef, useState } from "react";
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
    dialog.current?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      event.preventDefault();
      event.stopPropagation();
      onDone();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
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
        const cropped = await api.importAssetBytes(
          asset.conversationId,
          "Screenshot portion.png",
          Array.from(png),
        );
        await aui.composer().addAttachment(assetAttachment(cropped));
      }
      onDone();
    } catch (error) {
      notify("error", errorMessage(error));
      setWorking(false);
    }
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
        if (event.key === "Enter" && usable) {
          event.preventDefault();
          void attach(false);
        }
      }}
    >
      <p className="portion-picker__hint" id="portion-hint">
        Drag over the screenshot to choose what to attach.
      </p>
      <div className="portion-picker__stage">
        {url && (
          <div
            className="portion-picker__canvas"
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
