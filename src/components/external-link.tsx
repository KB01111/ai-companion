import type { ComponentProps } from "react";
import { api, errorMessage } from "@/lib/tauri";
import { notify } from "@/features/notices/notice-store";

/** Model text is inert until a real user activates an HTTP(S) link. */
export function ExternalLink({ href, children, ...props }: ComponentProps<"a">) {
  return (
    <a
      {...props}
      href={href}
      rel="noreferrer noopener"
      onClick={(event) => {
        event.preventDefault();
        if (!event.isTrusted || !href) return;
        let url: URL;
        try {
          url = new URL(href);
        } catch {
          return;
        }
        if (
          !["http:", "https:"].includes(url.protocol) ||
          !url.hostname ||
          url.username ||
          url.password
        )
          return;
        void api.openExternal(url.href).catch((error) => notify("error", errorMessage(error)));
      }}
    >
      {children}
    </a>
  );
}
