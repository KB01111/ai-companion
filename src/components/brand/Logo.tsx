import { useId } from "react";

import { cn } from "@/lib/utils";

/**
 * The Helios mark: a luminous core, an open orbit ring and a spark in the gap.
 * Keep the geometry in sync with scripts/make-icon.mjs, which renders the app icon.
 * `thinking` slowly orbits the spark while the assistant works.
 */
export function Logo({ className, thinking = false }: { className?: string; thinking?: boolean }) {
  const id = useId();
  const gradient = `${id}-g`;
  return (
    <svg
      viewBox="0 0 64 64"
      aria-hidden
      focusable="false"
      className={cn("size-6", className)}
      fill="none"
    >
      <defs>
        <linearGradient
          id={gradient}
          x1="10"
          y1="10"
          x2="54"
          y2="54"
          gradientUnits="userSpaceOnUse"
        >
          <stop offset="0" stopColor="var(--aurora-1, #50d7d7)" />
          <stop offset="1" stopColor="var(--aurora-2, #9a7dfa)" />
        </linearGradient>
      </defs>
      <circle cx="32" cy="32" r="8.6" fill={`url(#${gradient})`} />
      <g className={cn(thinking && "logo-orbit")} style={{ transformOrigin: "32px 32px" }}>
        <path
          d="M53.35 26.68A22 22 0 1 1 42.33 12.58"
          stroke={`url(#${gradient})`}
          strokeWidth="3.6"
          strokeLinecap="round"
        />
        <circle cx="49.34" cy="18.46" r="3.4" fill={`url(#${gradient})`} />
      </g>
    </svg>
  );
}
