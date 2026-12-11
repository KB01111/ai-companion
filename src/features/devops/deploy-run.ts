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
  { id: "live", label: "Live" },
];

export interface RunFacts {
  agentRunning: boolean;
  deployCall: DeployCall;
  /** The newest Dokploy deployment created since the run began. */
  latest: DeploymentRecord | undefined;
}

export interface RunProgress {
  activeIndex: number;
  status: ProcessStatus;
  log: string;
}

/**
 * Where an AI deploy stands. Nothing here is guessed: "Live" only shows once Dokploy itself has
 * reported the deployment as done, and a failure is pinned to the step that failed.
 */
export function deployProgress({ agentRunning, deployCall, latest }: RunFacts): RunProgress {
  if (deployCall === "none") {
    return agentRunning
      ? { activeIndex: 0, status: "running", log: "Choosing what to deploy" }
      : { activeIndex: 0, status: "error", log: "The agent stopped before starting a deployment" };
  }
  if (deployCall === "pending") {
    // A stopped assistant must reach a terminal state, or its card spins forever next to
    // "The assistant has finished" with no way to dismiss it.
    return agentRunning
      ? { activeIndex: 1, status: "running", log: "Starting the deployment on Dokploy" }
      : {
          activeIndex: 1,
          status: "error",
          log: "The assistant stopped while the deploy request was waiting",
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
    status: agentRunning ? "running" : "error",
    log: agentRunning
      ? "Building and starting the new version"
      : "The assistant stopped before Dokploy reported a result for this deployment",
  };
}

/**
 * The newest deployment that began at or after the run did (with a little clock-skew leeway).
 * A run aimed at one service only ever claims that service's deployments: another service's
 * deployment finishing inside the window must never render this run as "Live".
 */
export function latestSince(
  deployments: readonly DeploymentRecord[],
  startedAt: number,
  target?: { kind: "application" | "compose"; id: string },
): DeploymentRecord | undefined {
  const floor = startedAt - 60_000;
  return deployments.find(
    (deployment) =>
      Date.parse(deployment.createdAt) >= floor &&
      (!target || (deployment.target.kind === target.kind && deployment.target.id === target.id)),
  );
}
