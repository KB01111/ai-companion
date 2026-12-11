import { describe, expect, it } from "vitest";

import type { ConnectorView, RemoteTool } from "@/bindings";

import {
  findDokployConnector,
  findPendingDokployConnector,
  isDeploymentList,
  isDokployCall,
  parseDeployments,
  summarizeServices,
} from "./dokploy";

const record = (over: Record<string, unknown> = {}) => ({
  deploymentId: "d1",
  title: "Deploy",
  status: "done",
  createdAt: "2026-12-07T10:00:00.000Z",
  finishedAt: "2026-12-07T10:01:00.000Z",
  errorMessage: null,
  applicationId: "app-1",
  application: { applicationId: "app-1", name: "Web", appName: "web-abc" },
  compose: null,
  ...over,
});

const tool = (name: string): RemoteTool => ({
  name,
  nativeName: `mcp_7c437007d17640f59d6963e2cb78c52c_${name.length.toString(16).padStart(20, "0")}`,
  description: "",
  schema: {},
  enabled: true,
});

const view = (title: string, tools: RemoteTool[], enabled = true): ConnectorView => ({
  config: {
    id: title,
    title,
    transport: { type: "https", endpoint: "https://x.example/mcp", header: "x-api-key" },
    oauth: null,
    enabled,
    revision: 1,
    tools,
  },
  keySet: true,
  state: "toolsReady",
});

describe("parseDeployments", () => {
  it("reads a bare list, newest first", () => {
    const parsed = parseDeployments([
      record({ deploymentId: "old", createdAt: "2026-12-01T00:00:00.000Z" }),
      record({ deploymentId: "new", createdAt: "2026-12-07T00:00:00.000Z" }),
    ]);
    expect(parsed.map((d) => d.id)).toEqual(["new", "old"]);
  });

  it("unwraps { data }, JSON text and MCP content blocks", () => {
    const list = [record()];
    expect(parseDeployments({ success: true, data: list })).toHaveLength(1);
    expect(parseDeployments(JSON.stringify({ data: list }))).toHaveLength(1);
    expect(
      parseDeployments({ content: [{ type: "text", text: JSON.stringify({ data: list }) }] }),
    ).toHaveLength(1);
  });

  it("names applications and compose stacks", () => {
    const [app, stack] = parseDeployments([
      record(),
      record({
        deploymentId: "d2",
        createdAt: "2026-12-06T10:00:00.000Z",
        application: null,
        applicationId: null,
        composeId: "c-1",
        compose: { composeId: "c-1", name: "Stack", appName: "stack-x" },
      }),
    ]);
    expect(app?.target).toEqual({ kind: "application", id: "app-1", name: "Web" });
    expect(stack?.target).toEqual({ kind: "compose", id: "c-1", name: "Stack" });
  });

  it("carries failures and skips what it cannot read", () => {
    const parsed = parseDeployments([
      record({ status: "error", errorMessage: "build failed" }),
      record({ deploymentId: "x", status: "weird" }),
      { nothing: true },
      "text",
    ]);
    expect(parsed).toHaveLength(1);
    expect(parsed[0]).toMatchObject({ status: "error", error: "build failed" });
  });

  it("uses a flat application ID when the application relation is absent", () => {
    const [deployment] = parseDeployments([record({ application: null })]);
    expect(deployment?.target).toMatchObject({ kind: "application", id: "app-1" });
  });

  it("rejects malformed rows without treating their array as an empty listing", () => {
    const invalid = [
      record({ status: "constructor" }),
      record({ createdAt: "invalid date" }),
      record({ application: null, applicationId: null }),
    ];
    expect(parseDeployments(invalid)).toEqual([]);
    expect(isDeploymentList(invalid)).toBe(false);
  });

  it("returns nothing for unrecognised results", () => {
    expect(parseDeployments(undefined)).toEqual([]);
    expect(parseDeployments("not json")).toEqual([]);
    expect(parseDeployments({ data: "nope" })).toEqual([]);
  });
  it("distinguishes a recognised empty list from an unrecognised shape", () => {
    expect(isDeploymentList([])).toBe(true);
    expect(isDeploymentList({ data: [] })).toBe(true);
    expect(isDeploymentList([record()])).toBe(true);
    expect(isDeploymentList(undefined)).toBe(false);
    expect(isDeploymentList({ data: "nope" })).toBe(false);
  });
});

describe("tool matching", () => {
  it("matches a transcript tool against the selected connector's enabled catalog", () => {
    const deploy = tool("application-deploy");
    const connector = view("Dokploy", [deploy]).config;
    expect(isDokployCall(connector, deploy.nativeName, ["application-deploy"])).toBe(true);
    expect(isDokployCall(connector, deploy.nativeName, ["compose-redeploy"])).toBe(false);
    expect(isDokployCall(connector, "other__application-deploy", ["application-deploy"])).toBe(
      false,
    );
    const disabled = view("Dokploy", [{ ...deploy, enabled: false }]).config;
    expect(isDokployCall(disabled, deploy.nativeName, ["application-deploy"])).toBe(false);
  });
});

describe("connectors", () => {
  const full = [tool("application-deploy"), tool("deployment-allCentralized")];
  it("finds the enabled connector that offers the Dokploy tools", () => {
    expect(findDokployConnector([view("Other", []), view("Dokploy", full)])?.config.title).toBe(
      "Dokploy",
    );
    expect(findDokployConnector([view("Dokploy", full, false)])).toBeUndefined();
    expect(findDokployConnector([view("Dokploy", [tool("application-deploy")])])).toBeUndefined();
  });
  it("does not count a signature tool the user disabled in Settings", () => {
    const disabled = [
      tool("application-deploy"),
      { ...tool("deployment-allCentralized"), enabled: false },
    ];
    expect(findDokployConnector([view("Dokploy", disabled)])).toBeUndefined();
  });
  it("allows read-only setup without granting a deploy tool", () => {
    const readOnly = [tool("deployment-allCentralized")];
    expect(findDokployConnector([view("Dokploy", readOnly)])?.config.tools).toEqual(readOnly);
  });
  it("spots a Dokploy connector still waiting for tool discovery", () => {
    expect(findPendingDokployConnector([view("My Dokploy", [])])?.config.title).toBe("My Dokploy");
    expect(findPendingDokployConnector([view("Dokploy", full)])).toBeUndefined();
  });

  it("keeps a discovered, disabled toolset in setup until the user grants its tools", () => {
    const disabled = full.map((remote) => ({ ...remote, enabled: false }));
    expect(findPendingDokployConnector([view("Dokploy", disabled)])?.config.tools).toEqual(
      disabled,
    );
  });

  it("does not offer actions when a configured toolset needs credentials", () => {
    const viewWithoutKey = { ...view("Dokploy", full), state: "credentialRequired", keySet: false };
    expect(findDokployConnector([viewWithoutKey])).toBeUndefined();
    expect(findPendingDokployConnector([viewWithoutKey])).toBe(viewWithoutKey);
  });
});

describe("summarizeServices", () => {
  it("leads each service with its newest deployment and counts failures", () => {
    const deployments = parseDeployments([
      record({ deploymentId: "a", createdAt: "2026-12-07T10:00:00.000Z", status: "error" }),
      record({ deploymentId: "b", createdAt: "2026-12-06T10:00:00.000Z" }),
      record({
        deploymentId: "c",
        createdAt: "2026-12-05T10:00:00.000Z",
        application: { applicationId: "app-2", name: "Api" },
        applicationId: "app-2",
      }),
    ]);
    const services = summarizeServices(deployments);
    expect(services.map((s) => [s.name, s.latest.id, s.total, s.failed])).toEqual([
      ["Web", "a", 2, 1],
      ["Api", "c", 1, 0],
    ]);
  });
});
