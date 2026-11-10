import { useLayoutEffect, useRef, useState } from "react";
import type { AgentProfile, ContextAction, TransferKind, TransferReview } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { errorMessage } from "@/lib/tauri";

const labels = { embedding: "remote embeddings", sync: "Qdrant sync" } as const;

function Destination({ value }: { value: string }) {
  let entries: string[][] = [];
  try {
    const fields = JSON.parse(value) as Record<string, unknown>;
    entries = ["provider", "model", "endpoint", "collection"]
      .filter((key) => typeof fields[key] === "string")
      .map((key) => [key, String(fields[key])]);
  } catch {
    /* A plain-language disabled state has no destination fields. */
  }
  if (entries.length > 0)
    return (
      <dl className="space-y-1 rounded border p-2 text-xs">
        {entries.map(([key, text]) => (
          <div key={key}>
            <dt className="capitalize text-muted-foreground">{key}</dt>
            <dd className="break-all">{text}</dd>
          </div>
        ))}
      </dl>
    );
  return <p className="break-all rounded border p-2 text-xs">{value}</p>;
}

export function MemoryTransfers({
  profile,
  busy,
  preview,
  apply,
}: {
  profile: AgentProfile;
  busy: boolean;
  preview: (kind: TransferKind, enabled: boolean) => Promise<TransferReview>;
  apply: (action: ContextAction) => Promise<unknown>;
}) {
  const [review, setReview] = useState<TransferReview>();
  const [loading, setLoading] = useState(false);
  const [failure, setFailure] = useState<string>();
  const active = useRef(false);
  useLayoutEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
    };
  }, []);

  async function request(kind: TransferKind, enabled: boolean) {
    setLoading(true);
    setFailure(undefined);
    try {
      const next = await preview(kind, enabled);
      if (!active.current) return;
      if (next.profileId !== profile.id || next.kind !== kind || next.enabled !== enabled) {
        throw new Error(
          "The transfer review belongs to different profile settings. Refresh chat context.",
        );
      }
      setReview(next);
    } catch (error) {
      if (active.current) setFailure(errorMessage(error));
    } finally {
      if (active.current) setLoading(false);
    }
  }
  async function confirm() {
    if (!review || busy || loading) return;
    setLoading(true);
    setFailure(undefined);
    try {
      await apply({
        type: "applyMemoryTransfer",
        kind: review.kind,
        enabled: review.enabled,
        expectedProfileRevision: review.profileRevision,
        reviewHash: review.reviewHash,
      });
      if (active.current) setReview(undefined);
    } catch (error) {
      if (active.current) setFailure(errorMessage(error));
    } finally {
      if (active.current) setLoading(false);
    }
  }

  return (
    <section className="space-y-2 border-t pt-3" aria-label="Memory transfer controls">
      <h3 className="font-medium">Memory privacy</h3>
      <p className="text-xs text-muted-foreground">
        Remote embeddings and synchronization have separate consent. New or edited memory revisions
        stay local until reviewed.
      </p>
      {(["embedding", "sync"] as const).map((kind) => {
        const enabled =
          kind === "embedding" ? profile.remoteEmbeddingsEnabled : profile.syncEnabled;
        return (
          <div className="flex flex-wrap items-center gap-2" key={kind}>
            <span className="min-w-36 text-xs">
              {labels[kind]}: {enabled ? "Consent enabled" : "Off"}
            </span>
            <Button
              variant="outline"
              size="sm"
              disabled={busy || loading}
              onClick={() => void request(kind, true)}
            >
              Review {labels[kind]}
            </Button>
            {enabled && (
              <Button
                variant="ghost"
                size="sm"
                disabled={busy || loading}
                onClick={() => void request(kind, false)}
              >
                Disable {labels[kind]}
              </Button>
            )}
          </div>
        );
      })}
      {failure && !review && (
        <p role="alert" className="text-xs text-destructive">
          {failure}
        </p>
      )}
      <Dialog
        open={Boolean(review)}
        onOpenChange={(open) => {
          if (!open && !loading) {
            setReview(undefined);
            setFailure(undefined);
          }
        }}
      >
        <DialogContent className="max-h-[80vh] overflow-y-auto sm:max-w-xl">
          <DialogHeader>
            <DialogTitle>
              {review?.enabled ? "Review" : "Disable"}{" "}
              {review ? labels[review.kind] : "memory transfers"}
            </DialogTitle>
          </DialogHeader>
          {review && (
            <div className="space-y-3 text-sm">
              <p>
                {profile.name} profile · revision {review.profileRevision}
              </p>
              <p className="text-xs font-medium">Destination</p>
              <Destination value={review.destination} />
              {review.enabled ? (
                <>
                  <p>
                    Only these {review.records.length} approved records become eligible. New and
                    edited revisions require another review.
                  </p>
                  {review.kind === "embedding" && (
                    <p className="text-xs text-muted-foreground">
                      Retrieval queries are also sent to this embedding destination while consent is
                      enabled.
                    </p>
                  )}
                  <div
                    className="max-h-64 space-y-2 overflow-y-auto"
                    aria-label="Reviewed memory records"
                  >
                    {review.records.map((memory) => (
                      <article className="rounded border p-2" key={memory.id}>
                        <p className="text-xs text-muted-foreground">
                          {memory.profileId ?? "Shared preference"} · {memory.scope} · revision{" "}
                          {memory.revision} · {memory.id}
                        </p>
                        <p className="whitespace-pre-wrap">{memory.body}</p>
                        {(memory.projectId || memory.workspaceId) && (
                          <p className="break-all text-xs text-muted-foreground">
                            {memory.projectId ? `Project ${memory.projectId}` : ""}
                            {memory.workspaceId ? ` · Workspace ${memory.workspaceId}` : ""}
                          </p>
                        )}
                        <p className="text-xs text-muted-foreground">
                          Source chat {memory.sourceConversationId ?? "unknown"}
                          {memory.sourceMessageId ? ` · message ${memory.sourceMessageId}` : ""}
                        </p>
                        {memory.sourceIds.length > 0 && (
                          <p className="break-all text-xs text-muted-foreground">
                            Source references: {memory.sourceIds.join(", ")}
                          </p>
                        )}
                      </article>
                    ))}
                  </div>
                </>
              ) : (
                <p>
                  This stops new transfers from this profile. Use Forget on a memory to request
                  deletion of previously synchronized data.
                </p>
              )}
              {failure && (
                <p role="alert" className="text-destructive">
                  {failure}
                </p>
              )}
              <div className="flex flex-wrap gap-2">
                <Button disabled={busy || loading} onClick={() => void confirm()}>
                  {review.enabled ? "Enable reviewed records" : "Disable transfers"}
                </Button>
                <Button
                  variant="outline"
                  disabled={busy || loading}
                  onClick={() => void request(review.kind, review.enabled)}
                >
                  Refresh review
                </Button>
              </div>
            </div>
          )}
        </DialogContent>
      </Dialog>
    </section>
  );
}
