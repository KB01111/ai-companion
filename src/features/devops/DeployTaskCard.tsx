import { useAui, useAuiState } from "@assistant-ui/react";
import { HandPalmIcon } from "@phosphor-icons/react/dist/csr/HandPalm";

import { Button } from "@/components/ui/button";
import { DeploymentProcess } from "@/components/ui/deployment-process";
import { notify } from "@/features/notices/notice-store";
import { openWorkspacePage } from "@/features/workspace/workspace-page";
import { errorMessage } from "@/lib/tauri";
import { useApprovalPending } from "@/runtime/approvals-store";

import { DEPLOY_STAGES, deployProgress, taskDeployment } from "./deploy-run";
import { setDevopsTask, useDevops } from "./devops-store";
import { useDeployCall } from "./use-devops-thread";
import { useDokployConnection } from "./use-dokploy-connection";

/**
 * Follows the AI task the user just started: the deploy shows as a live process, anything else as
 * a one-line status. The agent's approval requests live in the chat, so this says when one waits.
 */
export function DeployTaskCard() {
  const aui = useAui();
  const { task, deployments, connectorId } = useDevops();
  const { connection } = useDokployConnection();
  const activeThread = useAuiState((s) => s.threadListItem.id);
  const running = useAuiState((s) => s.thread.isRunning);
  const connector = connection.state === "ready" ? connection.connector : undefined;
  const deployCall = useDeployCall(connector, task);
  const approvalPending = useApprovalPending();
  if (!task) return null;
  const showingTask = activeThread === task.threadId;

  const progress = deployProgress({
    agentRunning: running,
    deployCall,
    latest:
      connector && connector.id === connectorId
        ? taskDeployment(deployments, task.deploymentTitle, task.target)
        : undefined,
  });
  // Once the assistant has stopped, the card is always dismissible; deployProgress is terminal
  // in that state too, so the two never disagree about a wedged "running" spinner.
  const finished = showingTask && !running;

  function watchInChat() {
    if (!task) return;
    void Promise.resolve()
      .then(() => aui.threads().switchToThread(task.threadId))
      .then(() => openWorkspacePage("chat"))
      .catch((error: unknown) => notify("error", errorMessage(error)));
  }

  return (
    <section
      aria-label="Current task"
      className="animate-enter space-y-4 rounded-xl border bg-card p-4 @min-[42rem]/page:p-5"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="min-w-0">
          <h2 className="text-base font-semibold">{task.label}</h2>
          <p className="text-xs text-muted-foreground">
            {!showingTask
              ? "Open the task’s chat to check its status."
              : running
                ? "Your assistant is working on it."
                : "The assistant has finished."}
          </p>
        </div>
        <div className="flex gap-2">
          <Button size="sm" variant="outline" onClick={watchInChat}>
            Watch in chat
          </Button>
          {(finished || !showingTask) && (
            <Button size="sm" variant="ghost" onClick={() => setDevopsTask(undefined)}>
              Dismiss
            </Button>
          )}
        </div>
      </div>
      {showingTask && running && approvalPending && (
        <p
          role="status"
          className="flex items-center gap-2 rounded-lg border border-warning/40 bg-warning/10 px-3 py-2 text-sm"
        >
          <HandPalmIcon aria-hidden className="size-4 shrink-0" />
          Waiting for your approval. Open the chat to review the exact call.
        </p>
      )}
      {showingTask &&
        task.kind === "deploy" &&
        (progress.status === "unconfirmed" ? (
          <p role="status" className="text-sm text-muted-foreground">
            {progress.log}
          </p>
        ) : (
          <DeploymentProcess
            key={task.startedAt}
            stages={[...DEPLOY_STAGES]}
            activeIndex={progress.activeIndex}
            status={progress.status}
            log={progress.log}
          />
        ))}
    </section>
  );
}
