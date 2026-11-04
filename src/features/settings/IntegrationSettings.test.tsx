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
  await waitFor(() => expect(screen.getByLabelText("Connector credential")).toHaveValue(""));
  expect(screen.getByText(/Every tool call requires approval/)).toBeInTheDocument();
});
