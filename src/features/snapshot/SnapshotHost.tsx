import { useCallback, useEffect, useState } from "react";
import type { AssetRef } from "@/bindings";
import { hasOpenOverlay } from "@/components/layout/use-companion-bar";
import { PortionPicker } from "./PortionPicker";
import { SnapshotToolbar } from "./SnapshotToolbar";

/** The pill's camera button asks for the toolbar with this window event. */
export const OPEN_SNAPSHOT = "helios:open-snapshot";
/** Works whenever a Helios window has focus; the summon shortcut brings one forward first. */
export const SNAPSHOT_SHORTCUT = "Ctrl+Shift+S";

function isSnapshotShortcut(event: KeyboardEvent) {
  return (
    event.ctrlKey &&
    event.shiftKey &&
    !event.altKey &&
    !event.metaKey &&
    !event.repeat &&
    !event.isComposing &&
    event.key.toLowerCase() === "s"
  );
}

/** Lives inside the thread, where captures can be attached to the composer. */
export function SnapshotHost() {
  const [open, setOpen] = useState(false);
  const [portion, setPortion] = useState<AssetRef | null>(null);

  useEffect(() => {
    const show = () => {
      setPortion(null);
      setOpen(true);
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented || !isSnapshotShortcut(event)) return;
      // Another dialog or menu keeps the keyboard; the toolbar's own shortcut closes it.
      if (!open && hasOpenOverlay()) return;
      event.preventDefault();
      if (open) setOpen(false);
      else show();
    };
    window.addEventListener(OPEN_SNAPSHOT, show);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener(OPEN_SNAPSHOT, show);
      window.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const close = useCallback(() => {
    setOpen(false);
    requestAnimationFrame(() =>
      document.querySelector<HTMLTextAreaElement>(".aui-composer-input")?.focus(),
    );
  }, []);
  const donePortion = useCallback(() => {
    setPortion(null);
    requestAnimationFrame(() =>
      document.querySelector<HTMLTextAreaElement>(".aui-composer-input")?.focus(),
    );
  }, []);
  const choosePortion = useCallback((asset: AssetRef) => {
    setOpen(false);
    setPortion(asset);
  }, []);

  return (
    <>
      {open && <SnapshotToolbar onClose={close} onPortion={choosePortion} />}
      {portion && <PortionPicker asset={portion} onDone={donePortion} />}
    </>
  );
}
