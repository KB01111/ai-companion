import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { inspectLegacyPi, type LegacyPiInspection } from "@/runtime/legacy-pi";

export function LegacyPiInspector({ conversationId }: { conversationId: string }) {
  // A new owner gets a fresh component immediately; old results never flash in the next chat.
  return <Inspection key={conversationId} conversationId={conversationId} />;
}
function Inspection({ conversationId }: { conversationId: string }) {
  const [result, setResult] = useState<LegacyPiInspection>();
  const [loading, setLoading] = useState(false);
  const active = useRef<AbortController | null>(null);
  useEffect(() => () => active.current?.abort(), []);
  async function inspect() {
    active.current?.abort();
    const controller = new AbortController();
    active.current = controller;
    setLoading(true);
    setResult(undefined);
    try {
      const next = await inspectLegacyPi(conversationId, { signal: controller.signal });
      if (!controller.signal.aborted) setResult(next);
    } catch {
      if (!controller.signal.aborted)
        setResult({ status: "unavailable", records: [], truncated: false });
    } finally {
      if (!controller.signal.aborted) setLoading(false);
    }
  }
  return (
    <section className="space-y-2 border-t pt-3" aria-label="Legacy Pi checkpoints">
      <h3 className="font-medium">Preserved Pi checkpoints</h3>
      <p className="text-xs text-muted-foreground">
        Old or interrupted Pi work is preserved for inspection. Continuing this chat starts a fresh
        Prime run; no actions are replayed.
      </p>
      <Button variant="outline" size="sm" disabled={loading} onClick={() => void inspect()}>
        {loading ? "Inspecting…" : "Inspect old checkpoints"}
      </Button>
      {result && (
        <div className="space-y-2 text-xs" aria-live="polite">
          {result.status === "missing" && <p>No old Pi database was found.</p>}
          {result.status === "unsupported" && (
            <p>Cannot safely inspect this old database schema. Its records remain untouched.</p>
          )}
          {result.status === "unavailable" && (
            <p>Inspection is unavailable. Its records remain untouched.</p>
          )}
          {result.status === "limited" && (
            <p>
              The database exceeds the inspection limit. Incomplete ownership results are not shown.
            </p>
          )}
          {result.status === "ready" && result.records.length === 0 && (
            <p>No preserved checkpoints were found for this chat.</p>
          )}
          {result.truncated && (
            <p>
              Display limit reached. This view is incomplete; the saved records remain unchanged.
            </p>
          )}
          {result.records.map((record, index) => (
            <details className="rounded border p-2" key={index} open>
              <summary>{record.label}</summary>
              <pre className="mt-2 max-h-60 overflow-auto whitespace-pre-wrap break-all">
                {record.raw}
              </pre>
            </details>
          ))}
        </div>
      )}
    </section>
  );
}
