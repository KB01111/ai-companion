import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { vi, test, expect } from "vitest";
const h = vi.hoisted(() => ({
  state: vi.fn(),
  control: vi.fn(),
  preview: vi.fn(),
  windows: vi.fn(),
}));
vi.mock("@assistant-ui/react", () => ({ useAuiState: () => "owned-chat" }));
vi.mock("@/lib/tauri", () => ({
  hasNativeBackend: () => true,
  errorMessage: String,
  api: {
    automationState: h.state,
    automationControl: h.control,
    automationPreview: h.preview,
    automationWindows: h.windows,
  },
}));
import { AutomationPanel } from "./AutomationPanel";
test("explicit target action displays exact text before sending its bound approval", async () => {
  h.state.mockResolvedValue({
    runtimeInstalled: true,
    runtimeVersion: "157",
    target: {
      grant: "grant",
      target: "Owned target",
      expiresInSeconds: 900,
      history: [],
      observation: {
        revision: "revision",
        location: "https://example.com",
        screenshot: null,
        elements: [{ id: "7", role: "input", label: "Document title", editable: true }],
      },
    },
  });
  h.preview.mockResolvedValue({
    id: "approval-1",
    hash: "exact-hash",
    preview: {
      action: "Fill",
      target: "Owned target",
      params: [{ label: "Exact text", value: "New title" }],
      effect: "Changes external state",
      diff: null,
    },
  });
  h.control.mockResolvedValue("job");
  const user = userEvent.setup();
  render(<AutomationPanel />);
  await screen.findByText("Owned target");
  await user.selectOptions(screen.getByLabelText("Automation action"), "fill");
  await user.selectOptions(screen.getByLabelText("Observed element"), "7");
  await user.type(screen.getByLabelText("Exact action text"), "New title");
  await user.click(screen.getByRole("button", { name: "Preview action" }));
  await screen.findByText("Changes external state");
  expect(screen.getByText("New title", { selector: "dd" })).toBeVisible();
  expect(h.control).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Approve exact action" }));
  expect(h.preview).toHaveBeenCalledWith("owned-chat", {
    type: "fill",
    element: "7",
    text: "New title",
  });
  expect(h.control).toHaveBeenCalledWith("owned-chat", {
    type: "decide",
    id: "approval-1",
    hash: "exact-hash",
    approve: true,
  });
});
