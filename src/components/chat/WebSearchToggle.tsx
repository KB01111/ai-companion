import { GlobeIcon } from "@phosphor-icons/react/dist/csr/Globe";

import { notify } from "@/features/notices/notice-store";
import { updateSettings, useSettings } from "@/features/settings/settings-store";
import { errorMessage } from "@/lib/tauri";
import { cn } from "@/lib/utils";

/**
 * One-tap switch for whether the assistant may search the web. A single pill: the globe lights up
 * in the brand gradient while on, and goes quiet and struck-through while off.
 */
export function WebSearchToggle() {
  const { webSearchEnabled } = useSettings();
  return (
    <button
      type="button"
      role="switch"
      aria-checked={webSearchEnabled}
      aria-label="Web search"
      title={
        webSearchEnabled
          ? "Web search is on: the assistant can ask to search the web (you approve each search)."
          : "Web search is off: the assistant is not offered web tools."
      }
      onClick={() =>
        void updateSettings({ webSearchEnabled: !webSearchEnabled }).catch((e: unknown) =>
          notify("error", errorMessage(e)),
        )
      }
      className={cn(
        "no-drag group inline-flex h-7 items-center gap-1.5 rounded-full border px-2.5 text-xs outline-hidden",
        "transition-[background-color,border-color,color,scale] duration-150 active:scale-[0.96] motion-reduce:transition-none",
        "focus-visible:ring-1 focus-visible:ring-foreground/20 forced-colors:border-[ButtonText]",
        webSearchEnabled
          ? "border-[color-mix(in_oklch,var(--aurora-1)_45%,transparent)] bg-[color-mix(in_oklch,var(--aurora-1)_12%,transparent)] text-foreground"
          : "border-transparent text-muted-foreground hover:bg-foreground/[0.06]",
      )}
    >
      <span className="relative grid size-4 place-items-center">
        <GlobeIcon
          weight={webSearchEnabled ? "bold" : "regular"}
          className={cn("size-4 transition-colors", webSearchEnabled && "text-[var(--aurora-1)]")}
        />
        {!webSearchEnabled && (
          <span
            aria-hidden
            className="absolute h-px w-[18px] rotate-45 rounded bg-current opacity-80"
          />
        )}
      </span>
      <span>Web</span>
    </button>
  );
}
