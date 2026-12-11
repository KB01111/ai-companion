import { describe, expect, it } from "vitest";

import { DEPLOY_STAGES, deployProgress, latestSince } from "./deploy-run";
import type { DeploymentRecord } from "./dokploy";

const deployment = (over: Partial<DeploymentRecord> = {}): DeploymentRecord => ({
  id: "d",
  title: "Deploy",
  status: "running",
  createdAt: "2026-12-07T10:00:30.000Z",
  finishedAt: undefined,
  error: undefined,
  target: { kind: "application", id: "a", name: "Web" },
  ...over,
});

describe("deployProgress", () => {
  it("starts by planning while the agent works", () => {
    expect(
      deployProgress({ agentRunning: true, deployCall: "none", latest: undefined }),
    ).toMatchObject({ activeIndex: 0, status: "running" });
  });
  it("flags an agent that stopped without deploying", () => {
    expect(
      deployProgress({ agentRunning: false, deployCall: "none", latest: undefined }),
    ).toMatchObject({ activeIndex: 0, status: "error" });
  });
  it("moves to Trigger, and pins a refused request there", () => {
    expect(
      deployProgress({ agentRunning: true, deployCall: "pending", latest: undefined }),
    ).toMatchObject({ activeIndex: 1, status: "running" });
    expect(
      deployProgress({ agentRunning: true, deployCall: "failed", latest: undefined }),
    ).toMatchObject({ activeIndex: 1, status: "error" });
  });
  it("builds until Dokploy itself reports the deployment done", () => {
    expect(
      deployProgress({ agentRunning: true, deployCall: "ok", latest: undefined }),
    ).toMatchObject({
      activeIndex: 2,
      status: "running",
    });
    expect(
      deployProgress({
        agentRunning: true,
        deployCall: "ok",
        latest: deployment({ status: "running" }),
      }),
    ).toMatchObject({ activeIndex: 2, status: "running" });
    expect(
      deployProgress({
        agentRunning: false,
        deployCall: "ok",
        latest: deployment({ status: "done" }),
      }),
    ).toMatchObject({ activeIndex: DEPLOY_STAGES.length - 1, status: "ready" });
  });
  it("reaches a terminal state when the assistant stops mid-deploy", () => {
    expect(
      deployProgress({ agentRunning: false, deployCall: "pending", latest: undefined }),
    ).toMatchObject({ activeIndex: 1, status: "error" });
    expect(
      deployProgress({ agentRunning: false, deployCall: "ok", latest: undefined }),
    ).toMatchObject({ activeIndex: 2, status: "error" });
    expect(
      deployProgress({
        agentRunning: false,
        deployCall: "ok",
        latest: deployment({ status: "running" }),
      }),
    ).toMatchObject({ activeIndex: 2, status: "error" });
  });
  it("reports a failed build with its message", () => {
    expect(
      deployProgress({
        agentRunning: false,
        deployCall: "ok",
        latest: deployment({ status: "error", error: "npm ERR!" }),
      }),
    ).toMatchObject({ activeIndex: 2, status: "error", log: "npm ERR!" });
  });
});

describe("latestSince", () => {
  it("ignores deployments from before the run", () => {
    const start = Date.parse("2026-12-07T10:00:00.000Z");
    const older = deployment({ id: "old", createdAt: "2026-12-07T08:00:00.000Z" });
    const fresh = deployment({ id: "new" });
    expect(latestSince([fresh, older], start)?.id).toBe("new");
    expect(latestSince([older], start)).toBeUndefined();
  });
  it("only claims deployments of the targeted service", () => {
    const start = Date.parse("2026-12-07T10:00:00.000Z");
    const other = deployment({
      id: "other-done",
      status: "done",
      target: { kind: "application", id: "other", name: "Other" },
    });
    const mine = deployment({
      id: "mine",
      status: "running",
      target: { kind: "application", id: "a", name: "Web" },
    });
    const target = { kind: "application" as const, id: "a" };
    // Another service finishing inside the window must not satisfy this run.
    expect(latestSince([other], start, target)).toBeUndefined();
    expect(latestSince([other, mine], start, target)?.id).toBe("mine");
    expect(latestSince([other], start, { kind: "compose", id: "a" })).toBeUndefined();
  });
});
