import { useEffect, useState } from "react";
import type { CodingWorkspaceState, PatchReview } from "@/bindings";
import { Button } from "@/components/ui/button";
import { api, errorMessage } from "@/lib/tauri";
import { useStoreSelector } from "@/lib/store";
import { historyRevision } from "@/runtime/shared-state";
import { useConversationRun } from "@/runtime/conversation-run";
import { isUnresolvedCapabilityJob, useCapabilityJobs } from "@/runtime/capability-jobs";
import { FileTree } from "@/components/motion/file-tree";

export function CodingWorkspacePanel({ conversationId }: { conversationId: string }) {
  const revision = useStoreSelector(historyRevision, (value) => value);
  const { jobs } = useCapabilityJobs();
  const { isBusy: runBusy } = useConversationRun(conversationId);
  const [state, setState] = useState<CodingWorkspaceState>();
  const [error, setError] = useState<string>();
  const busy =
    runBusy ||
    jobs.some((job) => job.conversationId === conversationId && isUnresolvedCapabilityJob(job));
  const applied = jobs.find(
    (job) =>
      job.conversationId === conversationId &&
      job.status === "completed" &&
      job.result?.type === "codingPatch",
  );
  useEffect(() => {
    let alive = true;
    void api
      .getCodingWorkspaceState(conversationId)
      .then((value) => {
        if (alive) {
          setState(value);
          setError(undefined);
        }
      })
      .catch((cause) => {
        if (alive) setError(errorMessage(cause));
      });
    return () => {
      alive = false;
    };
  }, [conversationId, revision]);
  return (
    <section aria-label="Coding workspace" className="space-y-2 border-t pt-3">
      <h3 className="font-medium">Coding workspace</h3>
      {error && <p role="alert">{error}</p>}
      {state && (
        <CodingWorkspaceReview
          key={`${conversationId}:${revision}:${busy}`}
          state={state}
          busy={busy}
          prepare={(replacement) => api.prepareCodingWorkspace(conversationId, replacement)}
          preview={(id) => api.previewCodingPatch(conversationId, id)}
          apply={(review) =>
            api.applyCodingPatch(
              conversationId,
              review.checkoutId,
              review.workspaceRevision,
              review.reviewHash,
            )
          }
        />
      )}
      {applied?.result?.type === "codingPatch" && (
        <div role="status" className="space-y-1">
          <p>Last applied patch: {applied.result.appliedPaths.length} files</p>
          <ul>
            {applied.result.appliedPaths.map((path) => (
              <li key={path} className="break-all">
                {path}
              </li>
            ))}
          </ul>
          <p className="break-all text-xs text-muted-foreground">
            Review: {applied.result.reviewHash}
          </p>
        </div>
      )}
    </section>
  );
}

/** Each diff is reachable from the tree; every diff stays on the page so nothing applies unseen. */
const patchFileId = (path: string) => `patch-file-${encodeURIComponent(path)}`;

export function CodingWorkspaceReview({
  state,
  busy,
  prepare,
  preview,
  apply,
}: {
  state: CodingWorkspaceState;
  busy: boolean;
  prepare: (replacement?: { workspaceId: string; expectedRevision: number }) => Promise<unknown>;
  preview: (id: string) => Promise<PatchReview>;
  apply: (review: PatchReview) => Promise<unknown>;
}) {
  const [review, setReview] = useState<PatchReview>();
  const [shown, setShown] = useState<string | null>(null);
  const [working, setWorking] = useState(false);
  const [error, setError] = useState<string>();
  const current = state.workspaces.find((workspace) => workspace.id === state.currentId);
  const canApply =
    current?.status === "ready" &&
    current.id === review?.checkoutId &&
    current.revision === review.workspaceRevision;
  async function perform(action: () => Promise<unknown>) {
    setWorking(true);
    setError(undefined);
    setReview(undefined);
    try {
      await action();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setWorking(false);
    }
  }
  const disabled = busy || working;
  return (
    <div className="space-y-2">
      <p className="text-xs text-muted-foreground">
        Work starts from the repository’s committed HEAD in a private checkout. Uncommitted source
        changes are excluded.
      </p>
      <p className="break-all">
        Original repository: {state.originalPath ?? "Choose a repository using Workspace."}
      </p>
      {!state.available && (
        <p>Install a Helios build with the native Coding runtime to prepare a checkout.</p>
      )}
      {current?.baseRevision && (
        <p className="break-all">
          Base revision: <code>{current.baseRevision}</code> ({current.fileCount} files)
        </p>
      )}
      {!current && (
        <Button
          disabled={disabled || !state.available || !state.originalPath}
          onClick={() => void perform(() => prepare())}
        >
          Prepare private checkout
        </Button>
      )}
      {current && <p>Status: {current.status}</p>}
      {current && ["ready", "reconciliation"].includes(current.status) && (
        <div className="space-y-2">
          <p className="text-xs text-muted-foreground">
            Preparing fresh work starts again from the original repository's committed HEAD. This
            checkout's changes stay available for inspection and are not copied into the new
            checkout.
          </p>
          <Button
            variant="outline"
            disabled={disabled || !state.available}
            onClick={() =>
              void perform(() =>
                prepare({ workspaceId: current.id, expectedRevision: current.revision }),
              )
            }
          >
            Retain this work and prepare fresh checkout
          </Button>
        </div>
      )}
      {current?.status === "ready" && (
        <Button
          variant="outline"
          disabled={disabled}
          onClick={() =>
            void perform(async () => {
              setReview(await preview(current.id));
            })
          }
        >
          Review changed files
        </Button>
      )}
      {state.workspaces
        .filter((workspace) => workspace.error)
        .map((workspace) => (
          <p key={workspace.id} role="status">
            {workspace.error}
          </p>
        ))}
      {state.workspaces
        .filter(
          (workspace) =>
            workspace.baselineHash &&
            (workspace.id !== state.currentId || workspace.status !== "ready"),
        )
        .map((workspace) => (
          <div key={workspace.id} className="space-y-1 border-t pt-2">
            <p className="break-all">
              Retained checkout: {workspace.baseRevision} ({workspace.status})
            </p>
            <Button
              variant="outline"
              disabled={disabled}
              onClick={() =>
                void perform(async () => {
                  setReview(await preview(workspace.id));
                })
              }
            >
              Inspect retained checkout
            </Button>
          </div>
        ))}
      {review && (
        <div aria-label="Exact patch review" className="space-y-3">
          <p className="break-all">Apply to: {review.originalRepository}</p>
          {review.files.length === 0 && <p>No changed files.</p>}
          {review.files.length > 1 && (
            <FileTree
              label="Changed files"
              className="patch-file-tree"
              paths={review.files.map((file) => file.path)}
              value={shown}
              onValueChange={(path) => {
                setShown(path);
                const article = document.getElementById(patchFileId(path));
                article?.scrollIntoView({ block: "start", behavior: "smooth" });
                article?.focus({ preventScroll: true });
              }}
            />
          )}
          {review.files.map((file) => (
            <article
              key={file.path}
              id={patchFileId(file.path)}
              tabIndex={-1}
              className="scroll-mt-3 space-y-1 outline-none"
            >
              <h4 className="break-all font-medium">{file.path}</h4>
              {file.originalDiverged && (
                <p>
                  Original file differs from the committed base. Review the exact replacement below.
                </p>
              )}
              <pre className="max-h-80 overflow-auto whitespace-pre-wrap rounded border p-2 text-xs">
                {file.diff}
              </pre>
            </article>
          ))}
          {review.files.length > 0 && canApply && (
            <>
              <p className="text-xs text-muted-foreground">
                This action changes the original repository. Helios rechecks every original file
                before applying this exact patch.
              </p>
              <Button disabled={disabled} onClick={() => void perform(() => apply(review))}>
                Apply reviewed patch to original repository
              </Button>
            </>
          )}
        </div>
      )}
      {error && <p role="alert">{error}</p>}
    </div>
  );
}
