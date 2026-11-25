import { clsx, type ClassValue } from "clsx";
import { extendTailwindMerge } from "tailwind-merge";

/**
 * tailwind-merge only knows Tailwind's built-in text sizes; an unknown `text-*` class is taken for a
 * colour and silently dropped next to `text-muted-foreground`. These are the extra sizes defined in
 * styles/index.css (`--text-2xs`, `--text-caption`, `--text-ui`).
 */
const twMerge = extendTailwindMerge({
  extend: { theme: { text: ["2xs", "caption", "ui"] } },
});

/** Merge class names, letting later Tailwind utilities win. */
export function cn(...inputs: ClassValue[]): string {
  return twMerge(clsx(inputs));
}
