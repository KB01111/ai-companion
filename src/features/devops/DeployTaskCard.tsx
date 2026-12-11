import { useAuiState } from "@assistant-ui/react";
import { HandPalmIcon } from "@phosphor-icons/react/dist/csr/HandPalm";

import { Button } from "@/components/ui/button";
import { DeploymentProcess } from "@/components/ui/deployment-process";
import { useApprovalPending } from "@/runtime/approvals-store";
import { openWorkspacePage } from "@/features/workspace/workspace-page";

import { DEPLOY_STAGES, deployProgress, latestSince } from "./deploy-run";
import { setDevopsTask, useDevops } from "./devops-store";
import { useDeployCall } from "./use-devops-thread";

/**
 * Follows the AI task the user just started: the deploy shows as a live process, anything else as
 * a one-line status. The agent's approval requests live in the chat, so this says when one waits.
 */
export function DeployTaskCard() {
  const { task, deployments } = useDevops();
  const running = useAuiState((s) => s.thread.isRunning);
  const deployCall = useDeployCall();
  const approvalPending = useApprovalPending();
  if (!task) return null;

  const progress = deployProgress({
    agentRunning: running,
    deployCall,
    latest: latestSince(deployments, task.startedAt, task.target),
  });
  // Once the assistant has stopped, the card is always dismissible; deployProgress is terminal
  // in that state too, so the two never disagree about a wedged "running" spinner.
  const finished = !running;

  return (
    <section
      aria-label="Current task"
      className="animate-enter space-y-4 rounded-xl border bg-card p-4 @min-[42rem]/page:p-5"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="min-w-0">
          <h2 className="text-base font-semibold">{task.label}</h2>
          <p className="text-xs text-muted-foreground">
            {running ? "Your assistant is working on it." : "The assistant has finished."}
          </p>
        </div>
        <div className="flex gap-2">
          <Button size="sm" variant="outline" onClick={() => openWorkspacePage("chat")}>
            Watch in chat
          </Button>
          {finished && (
            <Button size="sm" variant="ghost" onClick={() => setDevopsTask(undefined)}>
              Dismiss
            </Button>
          )}
        </div>
      </div>
      {approvalPending && (
        <p
          role="status"
          className="flex items-center gap-2 rounded-lg border border-warning/40 bg-warning/10 px-3 py-2 text-sm"
        >
          <HandPalmIcon aria-hidden className="size-4 shrink-0" />
          Waiting for your approval. Open the chat to review the exact call.
        </p>
      )}
      {task.kind === "deploy" && (
        <DeploymentProcess
          key={task.startedAt}
          stages={[...DEPLOY_STAGES]}
          activeIndex={progress.activeIndex}
          status={progress.status}
          log={progress.log}
        />
      )}
    </section>
  );
}
