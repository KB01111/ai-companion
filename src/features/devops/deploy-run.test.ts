import { describe, expect, it } from "vitest";

import { DEPLOY_STAGES, deployProgress, taskDeployment } from "./deploy-run";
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
  it("leaves a stopped assistant's missing deployment unconfirmed", () => {
    expect(
      deployProgress({ agentRunning: false, deployCall: "none", latest: undefined }),
    ).toMatchObject({ activeIndex: 0, status: "unconfirmed" });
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
    ).toMatchObject({ activeIndex: 1, status: "unconfirmed" });
    expect(
      deployProgress({ agentRunning: false, deployCall: "ok", latest: undefined }),
    ).toMatchObject({ activeIndex: 2, status: "unconfirmed" });
    expect(
      deployProgress({
        agentRunning: false,
        deployCall: "ok",
        latest: deployment({ status: "running" }),
      }),
    ).toMatchObject({ activeIndex: 2, status: "unconfirmed" });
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

describe("taskDeployment", () => {
  it("ignores a concurrent deployment of the same service", () => {
    const mine = deployment({ id: "mine", title: "Helios token" });
    const concurrent = deployment({ id: "concurrent", status: "done" });
    expect(taskDeployment([concurrent, mine], "Helios token")?.id).toBe("mine");
    expect(taskDeployment([concurrent], "Helios token")).toBeUndefined();
  });
  it("only claims deployments of the targeted service", () => {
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
    expect(taskDeployment([other], "Deploy", target)).toBeUndefined();
    expect(taskDeployment([other, mine], "Deploy", target)?.id).toBe("mine");
    expect(taskDeployment([mine], "Deploy", { kind: "compose", id: "a" })).toBeUndefined();
  });
});
