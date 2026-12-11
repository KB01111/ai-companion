import type {
  DeploymentStage,
  DeploymentStatus as ProcessStatus,
} from "@/components/ui/deployment-process";

import type { DeploymentRecord } from "./dokploy";

/** How the agent's deploy tool call is going, as read from the conversation. */
export type DeployCall = "none" | "pending" | "ok" | "failed";

/** The four steps of an AI deploy; each maps to something the agent or Dokploy actually did. */
export const DEPLOY_STAGES: readonly DeploymentStage[] = [
  { id: "plan", label: "Plan" },
  { id: "trigger", label: "Trigger" },
  { id: "build", label: "Build" },
  { id: "complete", label: "Complete" },
];

export interface RunFacts {
  agentRunning: boolean;
  deployCall: DeployCall;
  /** The newest Dokploy deployment created since the run began. */
  latest: DeploymentRecord | undefined;
}

export interface RunProgress {
  activeIndex: number;
  status: ProcessStatus | "unconfirmed";
  log: string;
}

/**
 * The deployment completes when Dokploy reports it. An assistant stopping without a result
 * leaves an unconfirmed outcome.
 */
export function deployProgress({ agentRunning, deployCall, latest }: RunFacts): RunProgress {
  if (deployCall === "none") {
    return agentRunning
      ? { activeIndex: 0, status: "running", log: "Choosing what to deploy" }
      : { activeIndex: 0, status: "unconfirmed", log: "No deployment request was sent." };
  }
  if (deployCall === "pending") {
    // A stopped assistant must reach a terminal state, or its card spins forever next to
    // "The assistant has finished" with no way to dismiss it.
    return agentRunning
      ? { activeIndex: 1, status: "running", log: "Starting the deployment on Dokploy" }
      : {
          activeIndex: 1,
          status: "unconfirmed",
          log: "The request was still pending when the assistant stopped.",
        };
  }
  if (deployCall === "failed") {
    return { activeIndex: 1, status: "error", log: "Dokploy refused the deploy request" };
  }
  if (latest?.status === "done") {
    return { activeIndex: 3, status: "ready", log: "Deployment finished" };
  }
  if (latest?.status === "error" || latest?.status === "cancelled") {
    return {
      activeIndex: 2,
      status: "error",
      log: latest.error ?? `Deployment ${latest.status}`,
    };
  }
  return {
    activeIndex: 2,
    status: agentRunning ? "running" : "unconfirmed",
    log: agentRunning
      ? "Building and starting the new version"
      : "The request was sent. Check Dokploy for the deployment outcome.",
  };
}

/** Find the deployment tagged by the exact request, regardless of server clock skew. */
export function taskDeployment(
  deployments: readonly DeploymentRecord[],
  title: string | undefined,
  target?: { kind: "application" | "compose"; id: string },
): DeploymentRecord | undefined {
  if (!title) return undefined;
  return deployments.find(
    (deployment) =>
      deployment.title === title &&
      (!target || (deployment.target.kind === target.kind && deployment.target.id === target.id)),
  );
}
