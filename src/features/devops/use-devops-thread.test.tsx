import { render, renderHook } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";

import type { Connector } from "@/bindings";
import { devopsStore, type DevopsTask } from "./devops-store";
import { DevopsSync, useDeployCall } from "./use-devops-thread";

const state = vi.hoisted(() => ({
  thread: { messages: [] as { content: unknown[]; createdAt: Date }[], isRunning: true },
  threadListItem: { id: "task-chat" },
}));

vi.mock("@assistant-ui/react", () => ({
  useAuiState: (selector: (value: typeof state) => unknown) => selector(state),
}));
vi.mock("./use-dokploy-connection", () => ({
  useDokployConnection: () => ({ connection: { state: "ready", connector } }),
  useDokployPolling: vi.fn(),
}));

const listingId = "mcp_b3518db6ce8b45d7891525c3cb26d210_e18e4a5a4fbbd24b331e";
const deployId = "mcp_b3518db6ce8b45d7891525c3cb26d210_49d20f5483618f187665";
const connector: Connector = {
  id: "b3518db6-ce8b-45d7-8915-25c3cb26d210",
  title: "Dokploy",
  enabled: true,
  revision: 1,
  oauth: null,
  transport: { type: "https", endpoint: "https://owned.example/mcp", header: "x-api-key" },
  tools: [
    { name: "deployment-allCentralized", nativeName: listingId },
    { name: "application-redeploy", nativeName: deployId },
  ].map((tool) => ({ ...tool, description: "", schema: {}, enabled: true })),
};
const task: DevopsTask = {
  kind: "deploy",
  label: "Redeploying owned app",
  startedAt: 0,
  threadId: "task-chat",
  deploymentTitle: "Helios fixture",
  target: { kind: "application", id: "owned-app" },
};

beforeEach(() => {
  state.thread.messages = [];
  state.threadListItem.id = "task-chat";
  devopsStore.set({ deployments: [], syncedAt: undefined, task: undefined });
});

it("reads the real connector tool ID and ignores another tool's result", () => {
  const row = {
    deploymentId: "fixture",
    applicationId: "owned-app",
    status: "done",
    createdAt: "2026-12-10T12:00:00Z",
  };
  state.thread.messages = [
    {
      createdAt: new Date("2026-12-10T12:01:00Z"),
      content: [
        { type: "tool-call", toolName: listingId, result: { structuredContent: { data: [row] } } },
        { type: "tool-call", toolName: "other.deployment-allCentralized", result: [] },
      ],
    },
  ];
  render(<DevopsSync />);
  expect(devopsStore.get().connectorId).toBe(connector.id);
  expect(devopsStore.get().deployments.map((entry) => entry.id)).toEqual(["fixture"]);
});

it("uses the deploy call only when the conversation, title and target match", () => {
  state.thread.messages = [
    {
      createdAt: new Date("2026-12-10T12:01:00Z"),
      content: [
        {
          type: "tool-call",
          toolName: deployId,
          args: { title: "Helios fixture", applicationId: "owned-app" },
        },
        {
          type: "tool-call",
          toolName: deployId,
          args: { title: "Helios fixture", applicationId: "another-app" },
          result: { queued: true },
        },
      ],
    },
  ];
  const { result, rerender } = renderHook(() => useDeployCall(connector, task));
  expect(result.current).toBe("pending");
  state.threadListItem.id = "unrelated-chat";
  rerender();
  expect(result.current).toBe("none");
});
