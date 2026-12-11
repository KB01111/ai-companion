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

it("drops rows whose optional fields or dates are malformed, and restores newest first", async () => {
  const older = { ...row, id: "d0", createdAt: "2026-12-06T10:00:00.000Z" };
  window.localStorage.setItem(
    KEY,
    JSON.stringify({
      deployments: [
        older,
        row,
        { ...row, id: "bad-error", error: { message: "boom" } },
        { ...row, id: "bad-date", createdAt: "not a date" },
        { ...row, id: "bad-finished", finishedAt: 42 },
      ],
    }),
  );
  const { devopsStore } = await import("./devops-store");
  expect(devopsStore.get().deployments.map((d) => d.id)).toEqual(["d1", "d0"]);
});

it("starts empty when the stored text is not JSON", async () => {
  window.localStorage.setItem(KEY, "{nope");
  const { devopsStore } = await import("./devops-store");
  expect(devopsStore.get().deployments).toEqual([]);
});

it("saves a new listing for next time", async () => {
  const { devopsStore, recordDeployments } = await import("./devops-store");
  recordDeployments("connector-a", [row as never], 100);
  expect(devopsStore.get().connectorId).toBe("connector-a");
  expect(devopsStore.get().syncedAt).toBeTypeOf("number");
  expect(JSON.parse(window.localStorage.getItem(KEY) ?? "{}").deployments).toHaveLength(1);
});

it("keeps a newer listing when the user reopens an older transcript", async () => {
  const { devopsStore, recordDeployments } = await import("./devops-store");
  recordDeployments("connector-a", [row as never], 100);
  recordDeployments("connector-a", [], 90);
  expect(devopsStore.get().deployments).toHaveLength(1);
  expect(devopsStore.get().syncedAt).toBe(100);
});
