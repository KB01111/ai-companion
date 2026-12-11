import { Store, useStore } from "@/lib/store";
import { unchanged } from "@/lib/unchanged";

import type { DeploymentRecord } from "./dokploy";

/** An AI-driven deploy or check the user started from a page; the page follows it to the end. */
export interface DevopsTask {
  kind: "deploy" | "sync" | "assist";
  label: string;
  threadId: string;
  deploymentTitle?: string;
  /** Epoch ms the user started the task. */
  startedAt: number;
  /** The service this run targets, when the user picked one; progress must not borrow another's. */
  target?: { kind: "application" | "compose"; id: string };
}

export interface DevopsState {
  connectorId?: string;
  deployments: readonly DeploymentRecord[];
  /** Timestamp of the assistant message carrying the last listing. */
  syncedAt: number | undefined;
  task: DevopsTask | undefined;
}

const STORAGE_KEY = "helios.devops.snapshot";
const MAX_KEPT = 200;

const KINDS: readonly unknown[] = ["application", "compose"];
const STATUSES: readonly unknown[] = ["running", "queued", "done", "error", "cancelled"];

/** A stored snapshot may predate this shape or be hand-edited; only well-formed rows are kept. */
function isRecord(value: unknown): value is DeploymentRecord {
  if (typeof value !== "object" || value === null) return false;
  const row = value as Partial<DeploymentRecord>;
  const target = row.target;
  return (
    typeof row.id === "string" &&
    typeof row.title === "string" &&
    typeof row.createdAt === "string" &&
    !Number.isNaN(Date.parse(row.createdAt)) &&
    (row.finishedAt === undefined || typeof row.finishedAt === "string") &&
    (row.error === undefined || typeof row.error === "string") &&
    STATUSES.includes(row.status) &&
    typeof target === "object" &&
    target !== null &&
    KINDS.includes(target.kind) &&
    typeof target.id === "string" &&
    typeof target.name === "string"
  );
}

function load(): Pick<DevopsState, "connectorId" | "deployments" | "syncedAt"> {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return { deployments: [], syncedAt: undefined };
    const parsed = JSON.parse(raw) as Partial<DevopsState>;
    return {
      connectorId: typeof parsed.connectorId === "string" ? parsed.connectorId : undefined,
      deployments: Array.isArray(parsed.deployments)
        ? parsed.deployments
            .filter(isRecord)
            .sort((a, b) => Date.parse(b.createdAt) - Date.parse(a.createdAt))
            .slice(0, MAX_KEPT)
        : [],
      syncedAt:
        typeof parsed.syncedAt === "number" && Number.isFinite(new Date(parsed.syncedAt).getTime())
          ? parsed.syncedAt
          : undefined,
    };
  } catch {
    return { deployments: [], syncedAt: undefined };
  }
}

export const devopsStore = new Store<DevopsState>({ ...load(), task: undefined });

/** The last listing is only a convenience; a blocked or full store must never break the page. */
function persist(state: DevopsState): void {
  try {
    window.localStorage.setItem(
      STORAGE_KEY,
      JSON.stringify({
        connectorId: state.connectorId,
        deployments: state.deployments,
        syncedAt: state.syncedAt,
      }),
    );
  } catch {
    /* ignored */
  }
}

export function recordDeployments(
  connectorId: string,
  deployments: readonly DeploymentRecord[],
  observedAt: number,
): void {
  if (!Number.isFinite(observedAt)) return;
  devopsStore.update((state) => {
    if (connectorId === state.connectorId && observedAt < (state.syncedAt ?? 0)) return state;
    const next = unchanged<DevopsState>({
      ...state,
      connectorId,
      deployments: deployments.slice(0, MAX_KEPT),
      syncedAt: observedAt,
    })(state);
    if (next !== state) persist(next);
    return next;
  });
}

export function setDevopsTask(task: DevopsTask | undefined): void {
  devopsStore.update((state) => ({ ...state, task }));
}

export function useDevops(): DevopsState {
  return useStore(devopsStore);
}
