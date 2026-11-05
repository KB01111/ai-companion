import { str } from "./tool-labels";

/**
 * Shown while a web search or extract is in flight: a lens sweeps over result lines while a
 * soft pulse radiates from it. All motion is CSS, so it pauses with the window and is disabled
 * by reduced-motion and forced-colors.
 */
export function WebSearchAnimation({ toolName, args }: { toolName: string; args: unknown }) {
  const a = (typeof args === "object" && args !== null ? args : {}) as Record<string, unknown>;
  const extract = toolName === "tavily_extract";
  const target = str(a.query) ?? str(a.url) ?? "";
  return (
    <div
      role="status"
      aria-label={extract ? "Reading a web page" : "Searching the web"}
      className="flex items-center gap-3 border-t px-3 py-2.5"
    >
      <div className="relative grid size-11 shrink-0 place-items-center">
        <span
          aria-hidden
          className="search-pulse absolute inset-0 rounded-full border border-[var(--aurora-1)]"
        />
        <span
          aria-hidden
          className="search-pulse absolute inset-0 rounded-full border border-[var(--aurora-2)] [animation-delay:0.9s]"
        />
        <svg
          viewBox="0 0 40 28"
          className="relative w-10"
          fill="none"
          aria-hidden
          focusable="false"
        >
          {[6, 12, 18].map((y, i) => (
            <rect
              key={y}
              x="6"
              y={y}
              width={i === 1 ? 20 : 28}
              height="2.4"
              rx="1.2"
              className="search-line fill-muted-foreground"
              style={{ animationDelay: `${i * 0.22}s` }}
            />
          ))}
          <g className="search-sweep">
            <circle
              cx="20"
              cy="12"
              r="6.2"
              className="fill-background/70 stroke-foreground"
              strokeWidth="1.8"
            />
            <path
              d="m24.6 16.6 4.2 4.2"
              className="stroke-foreground"
              strokeWidth="2"
              strokeLinecap="round"
            />
          </g>
        </svg>
      </div>
      <div className="min-w-0 flex-1">
        <div className="text-xs font-medium">
          {extract ? "Reading source" : "Searching the web"}
          <span aria-hidden className="ml-0.5 inline-flex gap-0.5 align-middle">
            {[0, 1, 2].map((i) => (
              <span
                key={i}
                className="search-line size-[3px] rounded-full bg-muted-foreground"
                style={{ animationDelay: `${i * 0.2}s` }}
              />
            ))}
          </span>
        </div>
        {target && <div className="truncate text-xs text-muted-foreground">{target}</div>}
      </div>
    </div>
  );
}
