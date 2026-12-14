import type { AssetRef } from "@/bindings";
import { api } from "@/lib/tauri";

/** The full-resolution bytes of a stored asset, read in the backend's 256 KiB chunks. */
export async function readAssetBytes(asset: AssetRef): Promise<Uint8Array<ArrayBuffer>> {
  const out = new Uint8Array(asset.size);
  let offset = 0;
  while (offset < asset.size) {
    const chunk = await api.readAsset(asset.conversationId, asset.id, offset);
    if (!chunk.length) throw new Error("The screenshot ended unexpectedly.");
    out.set(chunk, offset);
    offset += chunk.length;
  }
  return out;
}

export type Rect = { x: number; y: number; width: number; height: number };

/** A rectangle drawn from one corner to the other, in any direction, kept inside the bounds. */
export function normalizeRect(
  from: { x: number; y: number },
  to: { x: number; y: number },
  bounds: { width: number; height: number },
): Rect {
  const clamp = (v: number, max: number) => Math.min(Math.max(v, 0), max);
  const x1 = clamp(Math.min(from.x, to.x), bounds.width);
  const y1 = clamp(Math.min(from.y, to.y), bounds.height);
  const x2 = clamp(Math.max(from.x, to.x), bounds.width);
  const y2 = clamp(Math.max(from.y, to.y), bounds.height);
  return { x: x1, y: y1, width: x2 - x1, height: y2 - y1 };
}

/** Map a rectangle on the shown image to the screenshot's own pixels. */
export function toImagePixels(
  rect: Rect,
  shown: { width: number; height: number },
  natural: { width: number; height: number },
): Rect {
  const sx = natural.width / shown.width;
  const sy = natural.height / shown.height;
  const x = Math.round(rect.x * sx);
  const y = Math.round(rect.y * sy);
  return {
    x,
    y,
    width: Math.max(1, Math.min(natural.width - x, Math.round(rect.width * sx))),
    height: Math.max(1, Math.min(natural.height - y, Math.round(rect.height * sy))),
  };
}

/** Cut `rect` (in image pixels) out of a decoded image as PNG bytes. */
export async function cropToPng(image: CanvasImageSource, rect: Rect): Promise<Uint8Array> {
  const canvas = document.createElement("canvas");
  canvas.width = rect.width;
  canvas.height = rect.height;
  const context = canvas.getContext("2d");
  if (!context) throw new Error("Could not prepare the cropped screenshot.");
  context.drawImage(image, rect.x, rect.y, rect.width, rect.height, 0, 0, rect.width, rect.height);
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/png"));
  if (!blob) throw new Error("Could not encode the cropped screenshot.");
  return new Uint8Array(await blob.arrayBuffer());
}
