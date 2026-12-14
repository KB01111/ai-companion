import { useAuiState } from "@assistant-ui/react";
import { useEffect, useState } from "react";

import { useSettings } from "@/features/settings/settings-store";
import { api } from "@/lib/tauri";

/** The pill lives beside the runtime so it can also reopen a failed startup. */
export const OPEN_RECENT_CHATS = "helios:open-recent-chats";

/** Overlays that need the window's room (and handle Escape themselves). */
export const OVERLAY_SELECTOR =
  '[role="dialog"], [role="menu"], [role="listbox"], [role="alertdialog"]';

/** An overlay someone can use; inert ones (such as development tools at rest) do not count. */
export const hasOpenOverlay = (): boolean =>
  Array.from(document.querySelectorAll(OVERLAY_SELECTOR)).some(
    // An overlay in its exit animation is still mounted but no longer in the way.
    (el) => !el.closest("[inert]") && el.getAttribute("data-state") !== "closed",
  );

function useOverlayOpen() {
  const [open, setOpen] = useState(false);
  useEffect(() => {
    const sync = () => setOpen(hasOpenOverlay());
    const observer = new MutationObserver(sync);
    observer.observe(document.body, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ["role", "inert"],
    });
    sync();
    return () => observer.disconnect();
  }, []);
  return open;
}

/**
 * An empty companion is a single "ask anything" bar, like a launcher: the native window shrinks
 * to the message box and only grows into the chat once there is a conversation (or an overlay
 * that needs the room). The layout follows `data-companion-bar` on `<html>`; the window follows
 * the measured height of the message box.
 */
export function useCompanionBar() {
  const { presentation } = useSettings();
  const empty = useAuiState((s) => s.thread.messages.length === 0 && !s.thread.isLoading);
  const overlay = useOverlayOpen();
  const bar = presentation === "panel" && empty && !overlay;

  useEffect(() => {
    const root = document.documentElement;
    if (!bar) {
      delete root.dataset.companionBar;
      void api.fitCompanion(null).catch(() => undefined);
      return;
    }
    root.dataset.companionBar = "true";
    const composer = document.querySelector<HTMLElement>(".aui-composer-root");
    let sent = 0;
    const fit = () => {
      const height = Math.ceil(composer?.getBoundingClientRect().height ?? 0);
      if (height <= 0 || height === sent) return;
      sent = height;
      void api.fitCompanion(height).catch(() => undefined);
    };
    fit();
    if (!composer || typeof ResizeObserver !== "function") return;
    const observer = new ResizeObserver(fit);
    observer.observe(composer);
    return () => {
      observer.disconnect();
      delete root.dataset.companionBar;
    };
  }, [bar]);
}
