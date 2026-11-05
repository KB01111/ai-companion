import type { Citation } from "@/bindings";
import { api } from "@/lib/tauri";
export function SourcePanel({ sources }: { sources: readonly Citation[] }) {
  return (
    <details open className="my-2 rounded-lg border border-border p-3 text-sm">
      <summary className="cursor-pointer font-medium text-primary">
        Sources ({sources.length})
      </summary>
      <ol className="mt-2 space-y-3">
        {sources.map((source) => (
          <li key={source.id}>
            {source.url.startsWith("helios-knowledge:") ? (
              <p className="font-medium">{source.title}</p>
            ) : (
              <button
                className="text-left text-primary underline underline-offset-2"
                onClick={() => void api.openExternal(source.url).catch(() => undefined)}
              >
                {source.title}
              </button>
            )}
            <p className="break-all text-xs text-muted-foreground">
              {source.url.startsWith("helios-knowledge:") ? "Local project knowledge" : source.url}
            </p>
            {source.retrievedAt && (
              <p className="text-xs text-muted-foreground">
                Retrieved {new Date(source.retrievedAt).toLocaleString()}
              </p>
            )}
            <p className="mt-1 whitespace-pre-wrap">{source.excerpt}</p>
          </li>
        ))}
      </ol>
    </details>
  );
}
