import { notify } from "@/features/notices/notice-store";

import { api, errorMessage } from "./tauri";

/**
 * Opens a plain HTTP(S) link in the system browser. Anything else (other schemes, credentials in
 * the URL, no host) is ignored. Callers must only invoke this from a trusted user gesture.
 */
export function openHttpUrl(href: string | undefined): void {
  if (!href) return;
  let url: URL;
  try {
    url = new URL(href);
  } catch {
    return;
  }
  if (!["http:", "https:"].includes(url.protocol) || !url.hostname || url.username || url.password)
    return;
  void api.openExternal(url.href).catch((error) => notify("error", errorMessage(error)));
}
