import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
const { api } = vi.hoisted(() => ({
  api: {
    exportConversation: vi.fn(),
    backupData: vi.fn(),
    restoreData: vi.fn(),
    resetData: vi.fn(),
    exportDiagnostics: vi.fn(),
  },
}));
vi.mock("@/lib/tauri", () => ({ api, errorMessage: (e: Error) => e.message }));
vi.mock("@assistant-ui/react", () => ({
  useAuiState: (select: (s: unknown) => unknown) =>
    select({ threadListItem: { remoteId: "selected-chat" } }),
}));
import { DataSettings } from "./DataSettings";
beforeEach(() => {
  Object.values(api).forEach((fn) => fn.mockReset().mockResolvedValue(false));
});
it("keeps credentials by default and requires explicit selection to request their deletion", async () => {
  render(<DataSettings />);
  await userEvent.click(screen.getByRole("button", { name: "Reset app data…" }));
  expect(api.resetData).toHaveBeenLastCalledWith(false);
  await userEvent.click(screen.getByRole("checkbox"));
  await userEvent.click(screen.getByRole("button", { name: "Reset app data…" }));
  expect(api.resetData).toHaveBeenLastCalledWith(true);
});
it("exports the selected ID and surfaces native refusal without reporting success", async () => {
  api.exportConversation.mockRejectedValue(new Error("Stop the assistant first"));
  render(<DataSettings />);
  await userEvent.click(screen.getByRole("button", { name: "Export current conversation" }));
  expect(api.exportConversation).toHaveBeenCalledWith("selected-chat");
  expect(await screen.findByRole("status")).toHaveTextContent("Stop the assistant first");
});
