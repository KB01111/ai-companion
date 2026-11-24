import { cn } from "@/lib/utils";

import { splitKeys } from "./shortcuts";

/** A key combination, one keycap per key. */
export function Keys({ keys, className }: { keys: string; className?: string }) {
  return (
    <span className={cn("inline-flex items-center gap-1", className)}>
      {splitKeys(keys).map((key) => (
        <kbd
          key={key}
          className="rounded-md border bg-background/60 px-1.5 py-0.5 font-sans text-caption leading-4 text-muted-foreground"
        >
          {key}
        </kbd>
      ))}
    </span>
  );
}
