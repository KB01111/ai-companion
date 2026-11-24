import type { ComponentProps } from "react";
import { openHttpUrl } from "@/lib/open-http-url";

/** Model text is inert until a real user activates an HTTP(S) link. */
export function ExternalLink({ href, children, ...props }: ComponentProps<"a">) {
  return (
    <a
      {...props}
      href={href}
      rel="noreferrer noopener"
      onClick={(event) => {
        event.preventDefault();
        if (!event.isTrusted) return;
        openHttpUrl(href);
      }}
    >
      {children}
    </a>
  );
}
