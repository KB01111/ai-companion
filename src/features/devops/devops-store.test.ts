import { afterEach, beforeEach, expect, it, vi } from "vitest";

const KEY = "helios.devops.snapshot";
const row = {
  id: "d1",
  title: "Deploy",
  status: "done",
  createdAt: "2026-12-07T10:00:00.000Z",
  target: { kind: "application", id: "a", name: "Web" },
};

beforeEach(() => {
  vi.resetModules();
  window.localStorage.clear();
});
afterEach(() => window.localStorage.clear());

it("restores the last listing", async () => {
  window.localStorage.setItem(KEY, JSON.stringify({ syncedAt: 5, deployments: [row] }));
  const { devopsStore } = await import("./devops-store");
  expect(devopsStore.get().deployments).toEqual([row]);
  expect(devopsStore.get().syncedAt).toBe(5);
});

it("drops rows from an older or damaged snapshot instead of crashing", async () => {
  window.localStorage.setItem(
    KEY,
    JSON.stringify({ deployments: [row, { deploymentId: "raw", status: "done" }, null, 3] }),
  );
  const { devopsStore } = await import("./devops-store");
  expect(devopsStore.get().deployments).toEqual([row]);
});

it("starts empty when the stored text is not JSON", async () => {
  window.localStorage.setItem(KEY, "{nope");
  const { devopsStore } = await import("./devops-store");
  expect(devopsStore.get().deployments).toEqual([]);
});

it("saves a new listing for next time", async () => {
  const { devopsStore, recordDeployments } = await import("./devops-store");
  recordDeployments([row as never]);
  expect(devopsStore.get().syncedAt).toBeTypeOf("number");
  expect(JSON.parse(window.localStorage.getItem(KEY) ?? "{}").deployments).toHaveLength(1);
});
