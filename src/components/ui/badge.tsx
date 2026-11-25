import type { HTMLAttributes, ReactNode } from "react";

import { cn } from "@/lib/utils";

/**
 * Status tones colour the leading dot; label tones colour the text and border of a dot-less badge.
 * Only `live` animates (the dot pings), and it is meant for work happening right now: a feature
 * that is merely on or available is `ready`.
 */
export type BadgeTone =
  | "ok"
  | "accent"
  | "warn"
  | "live"
  | "ready"
  | "done"
  | "fail"
  | "off";

type BadgeProps = Omit<HTMLAttributes<HTMLElement>, "children"> & {
  tone?: BadgeTone;
  /** Lead with a status dot (for states); without it the badge is a quiet label. */
  dot?: boolean;
  /** Render as a paragraph where the badge stands on its own line in a block of text. */
  as?: "span" | "p";
  children: ReactNode;
};

/** A small pill for a state or a count: one shape for every badge, chip and status in the app. */
export function Badge({ tone, dot = false, as = "span", className, children, ...props }: BadgeProps) {
  const Tag = as;
  return (
    <Tag
      data-slot="badge"
      data-tone={tone}
      data-dot={dot || undefined}
      className={cn("badge", className)}
      {...props}
    >
      {dot && <span aria-hidden className="status-dot" />}
      {children}
    </Tag>
  );
}
