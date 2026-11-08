import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { hasNativeBackend } from "@/lib/tauri";

/** Presentation state only; native window commands remain the source of truth. */
export function useWindowChrome() {
  const [focused, setFocused] = useState(() => document.hasFocus());
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    const onFocus = () => setFocused(true);
    const onBlur = () => setFocused(false);
    window.addEventListener("focus", onFocus);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("blur", onBlur);
    };
  }, []);

  useEffect(() => {
    if (!hasNativeBackend()) return;
    const native = getCurrentWindow();
    let disposed = false;
    let revision = 0;
    let off: (() => void) | undefined;
    const sync = () => {
      const request = ++revision;
      void native
        .isMaximized()
        .then((value) => {
          if (!disposed && request === revision) setMaximized(value);
        })
        .catch(() => undefined);
    };
    void native
      .onResized(sync)
      .then((unlisten) => {
        if (disposed) unlisten();
        else {
          off = unlisten;
          sync();
        }
      })
      .catch(() => undefined);
    sync();
    return () => {
      disposed = true;
      off?.();
    };
  }, []);

  return { focused, maximized };
}
