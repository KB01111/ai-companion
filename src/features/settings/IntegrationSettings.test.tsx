import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
const native = vi.hoisted(() => ({
  state: vi.fn(async () => []),
  action: vi.fn(async () => "job"),
}));
vi.mock("@/lib/tauri", () => ({
  api: { integrationState: native.state, integrationAction: native.action },
  errorMessage: String,
}));
import { IntegrationSettings } from "./IntegrationSettings";
it("saves a scoped connector credential and clears the password form", async () => {
  render(<IntegrationSettings />);
  fireEvent.click(screen.getByRole("button", { name: "Add connector" }));
  fireEvent.change(screen.getByLabelText("Connector name"), { target: { value: "Owned MCP" } });
  fireEvent.change(screen.getByLabelText("HTTPS endpoint"), {
    target: { value: "https://owned.example/mcp" },
  });
  fireEvent.change(screen.getByLabelText("Connector credential"), {
    target: { value: "opaque-owned-key" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Save connector" }));
  await waitFor(() =>
    expect(native.action).toHaveBeenCalledWith(
      expect.objectContaining({
        type: "save",
        key: "opaque-owned-key",
        config: expect.objectContaining({ tools: [], enabled: true }),
      }),
    ),
  );
  // The form closes on save, so the typed credential is gone from the page.
  await waitFor(() =>
    expect(screen.queryByLabelText("Connector credential")).not.toBeInTheDocument(),
  );
  fireEvent.click(screen.getByRole("button", { name: "Add connector" }));
  expect(screen.getByLabelText("Connector credential")).toHaveValue("");
  expect(screen.getByText(/Every tool call requires approval/)).toBeInTheDocument();
});

it("lists a connector's state and switches one of its tools", async () => {
  native.state.mockResolvedValue([
    {
      keySet: false,
      state: "credentialRequired",
      config: {
        id: "c1",
        title: "Docs",
        transport: { type: "https", endpoint: "https://docs.example/mcp", header: "authorization" },
        oauth: null,
        publicNetworkOnly: true,
        enabled: true,
        revision: 1,
        tools: [
          {
            name: "search",
            nativeName: "mcp_c1_search",
            description: "Find",
            schema: {},
            enabled: false,
          },
        ],
      },
    },
  ] as never);
  render(<IntegrationSettings />);
  expect(await screen.findByText("Needs a credential")).toBeInTheDocument();
  expect(screen.getByText("docs.example")).toBeInTheDocument();
  expect(screen.getByText("From a plugin")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Tools of Docs" }));
  fireEvent.click(screen.getByRole("switch", { name: "Allow search" }));
  await waitFor(() =>
    expect(native.action).toHaveBeenCalledWith({
      type: "tool",
      id: "c1",
      name: "mcp_c1_search",
      enabled: true,
    }),
  );
});
