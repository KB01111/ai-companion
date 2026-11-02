import { WarningCircleIcon as AlertCircle } from "@phosphor-icons/react/dist/csr/WarningCircle";
import { InfoIcon as Info } from "@phosphor-icons/react/dist/csr/Info";
import { XIcon as X } from "@phosphor-icons/react/dist/csr/X";

import { cn } from "@/lib/utils";

import { dismiss, useNotices } from "./notice-store";

export function NoticeHost() {
  const notices = useNotices();
  return (
    <div
      className="pointer-events-none absolute inset-x-0 bottom-20 z-30 flex flex-col items-center gap-2 px-4"
      role="status"
      aria-live="polite"
    >
      {notices.map((n) => (
        <div
          key={n.id}
          className={cn(
            "animate-enter pointer-events-auto flex max-w-md items-start gap-2 rounded-xl border bg-popover px-3 py-2 text-sm shadow-pop",
            n.kind === "error" && "border-destructive/40",
          )}
        >
          {n.kind === "error" ? (
            <AlertCircle className="mt-0.5 size-4 shrink-0 text-destructive" />
          ) : (
            <Info className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
          )}
          <span className="min-w-0 break-words">{n.text}</span>
          <button
            type="button"
            className="-mr-1 rounded p-0.5 text-muted-foreground hover:text-foreground"
            aria-label="Dismiss"
            onClick={() => dismiss(n.id)}
          >
            <X className="size-3.5" />
          </button>
        </div>
      ))}
    </div>
  );
}
