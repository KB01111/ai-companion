import type { ReactNode } from "react";

import { cn } from "@/lib/utils";

interface SettingsGroupProps {
  title: string;
  description?: ReactNode;
  /** Shown at the right of the heading, for a value or a small action. */
  aside?: ReactNode;
  children: ReactNode;
  className?: string;
}

/** A titled card of related settings rows. */
export function SettingsGroup({
  title,
  description,
  aside,
  children,
  className,
}: SettingsGroupProps) {
  return (
    <section aria-label={title} className={cn("settings-group", className)}>
      <header className="mb-2 flex items-end justify-between gap-4 px-1">
        <div className="min-w-0">
          <h3 className="text-caption font-medium tracking-[0.14em] text-muted-foreground uppercase">
            {title}
          </h3>
          {description && <p className="mt-0.5 text-xs text-muted-foreground">{description}</p>}
        </div>
        {aside && <div className="shrink-0">{aside}</div>}
      </header>
      <div className="settings-card divide-y rounded-xl border bg-card px-4">{children}</div>
    </section>
  );
}
