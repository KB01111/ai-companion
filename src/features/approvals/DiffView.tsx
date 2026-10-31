import type { DiffPreview } from "@/bindings";
import { cn } from "@/lib/utils";

function lineClass(line: string): string {
  if (line.startsWith("+++") || line.startsWith("---")) return "text-muted-foreground";
  if (line.startsWith("@@")) return "text-sky-400/90";
  if (line.startsWith("+")) return "bg-success/10 text-success";
  if (line.startsWith("-")) return "bg-destructive/10 text-destructive";
  return "text-muted-foreground";
}

/** A unified diff, coloured by line. Rendering text nodes only: file content is never HTML. */
export function DiffView({ diff, className }: { diff: DiffPreview; className?: string }) {
  const lines = diff.unified.split("\n");
  return (
    <div className={cn("overflow-hidden rounded-lg border bg-background/60", className)}>
      <div className="flex items-center justify-between border-b px-3 py-1.5 text-xs text-muted-foreground">
        <span>{diff.isNewFile ? "New file" : "Changes"}</span>
        <span className="font-mono">
          <span className="text-success">+{diff.added}</span>{" "}
          <span className="text-destructive">−{diff.removed}</span>
        </span>
      </div>
      <pre
        data-selectable
        className="max-h-56 overflow-auto py-1 font-mono text-[12px] leading-5 whitespace-pre"
        aria-label="Proposed changes"
      >
        {lines.map((line, i) => (
          <div key={i} className={cn("px-3", lineClass(line))}>
            {line || " "}
          </div>
        ))}
        {diff.truncated && <div className="px-3 text-muted-foreground">… diff truncated</div>}
      </pre>
    </div>
  );
}
