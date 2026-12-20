import { fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";

import type { Connector } from "@/bindings";
import { workspacePageStore } from "@/features/workspace/workspace-page";

import { devopsStore } from "./devops-store";
import type { DeploymentRecord } from "./dokploy";
import type { DokployConnection } from "./use-dokploy-connection";

const launch = vi.fn();
let connection: DokployConnection = { state: "missing" };

vi.mock("./use-dokploy-connection", () => ({
  useDokployConnection: () => ({ connection, error: "", refresh: vi.fn() }),
}));
vi.mock("./use-devops-thread", () => ({
  useDevopsLaunch: () => ({ launch, busy: false }),
  useDeployCall: () => "none",
}));
vi.mock("./DeployTaskCard", () => ({ DeployTaskCard: () => null }));

import { DeploymentsPage } from "./DeploymentsPage";

const ready: DokployConnection = {
  state: "ready",
  connector: {
    id: "test-connector",
    tools: [
      "application-deploy",
      "application-redeploy",
      "compose-redeploy",
      "deployment-allCentralized",
      "deployment-readLogs",
      "project-all",
    ].map((name) => ({
      name,
      nativeName: `test_${name}`,
      description: "",
      schema: {},
      enabled: true,
    })),
  } as Connector,
};

const deployment = (over: Partial<DeploymentRecord>): DeploymentRecord => ({
  id: "d1",
  title: "Deploy",
  status: "done",
  createdAt: new Date().toISOString(),
  finishedAt: undefined,
  error: undefined,
  target: { kind: "application", id: "app-1", name: "Web" },
  ...over,
});

beforeEach(() => {
  launch.mockReset();
  connection = { state: "missing" };
  devopsStore.set({ deployments: [], syncedAt: undefined, task: undefined });
});

it("asks for the Dokploy connection before anything else", () => {
  render(<DeploymentsPage />);
  expect(screen.getByRole("form", { name: "Dokploy connection" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /Deploy with AI/ })).not.toBeInTheDocument();
});

it("explains the empty state once connected", () => {
  connection = ready;
  render(<DeploymentsPage />);
  expect(screen.getByText(/No deployments loaded yet/)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: /Deploy with AI/ })).toBeEnabled();
});

it("lists services with their state and redeploys one in a click", () => {
  connection = ready;
  devopsStore.set({
    connectorId: "test-connector",
    deployments: [
      deployment({
        id: "a",
        status: "error",
        createdAt: "2026-01-02T00:00:00.000Z",
        target: { kind: "compose", id: "c1", name: "Stack" },
      }),
      deployment({ id: "b", createdAt: "2026-01-01T00:00:00.000Z" }),
    ],
    syncedAt: Date.now(),
    task: undefined,
  });
  render(<DeploymentsPage />);
  const rows = within(screen.getByRole("list", { name: "Services" })).getAllByRole("listitem");
  expect(rows).toHaveLength(2);
  const list = within(screen.getByRole("list", { name: "Services" }));
  expect(list.getByText("Failed")).toBeInTheDocument();
  expect(list.getByText("Succeeded")).toBeInTheDocument();
  fireEvent.click(screen.getAllByRole("button", { name: /Redeploy/ })[0]!);
  expect(launch).toHaveBeenCalledWith(
    expect.objectContaining({ kind: "deploy", label: "Redeploying Stack" }),
    expect.stringContaining("compose-redeploy"),
  );
});

it("offers to diagnose a failed service", () => {
  connection = ready;
  devopsStore.set({
    connectorId: "test-connector",
    deployments: [deployment({ status: "error" })],
    syncedAt: Date.now(),
    task: undefined,
  });
  render(<DeploymentsPage />);
  fireEvent.click(screen.getByRole("button", { name: /Diagnose/ }));
  expect(launch).toHaveBeenCalledWith(
    expect.objectContaining({ kind: "assist" }),
    expect.stringContaining("deployment-readLogs"),
  );
});

it("keeps a previous connector's deployments out of the selected connector's page", () => {
  connection = ready;
  devopsStore.set({
    connectorId: "previous-connector",
    deployments: [deployment({})],
    syncedAt: Date.now(),
    task: undefined,
  });
  render(<DeploymentsPage />);
  expect(screen.getByText(/No deployments loaded yet/)).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /Redeploy/ })).not.toBeInTheDocument();
});

it("lets the user return to chat from the page header", () => {
  workspacePageStore.set("deployments");
  render(<DeploymentsPage />);
  fireEvent.click(screen.getByRole("button", { name: "Back to chat" }));
  expect(workspacePageStore.get()).toBe("chat");
});
