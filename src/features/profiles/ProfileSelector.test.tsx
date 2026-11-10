import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { conversation } from "../../../tests/fixtures";

const h = vi.hoisted(() => ({
  localId: "local-personal",
  remoteId: "personal",
  profile: "personal",
  select: vi.fn(),
  switch: vi.fn(),
  put: vi.fn(),
}));
vi.mock("@assistant-ui/react", () => ({
  useAui: () => ({ threads: () => ({ switchToThread: h.switch }) }),
  useAuiState: (select: (state: unknown) => unknown) =>
    select({ threadListItem: { id: h.localId, remoteId: h.remoteId } }),
}));
vi.mock("@/features/conversations/conversation-store", () => ({
  useConversation: () => ({ profileId: h.profile }),
  putConversation: h.put,
}));
vi.mock("@/lib/tauri", () => ({
  api: { selectProfileConversation: h.select },
  errorMessage: String,
}));
import { ProfileSelector } from "./ProfileSelector";

beforeEach(() => {
  h.localId = "local-personal";
  h.remoteId = "personal";
  h.profile = "personal";
  h.select.mockReset();
  h.switch.mockReset();
  h.put.mockReset();
});
it("selects another owned conversation instead of changing the current conversation profile", async () => {
  const selected = conversation({ id: "coding", profileId: "coding" });
  h.select.mockResolvedValue(selected);
  render(<ProfileSelector />);
  fireEvent.change(screen.getByRole("combobox", { name: "Profile" }), {
    target: { value: "coding" },
  });
  await waitFor(() => expect(h.switch).toHaveBeenCalledWith("coding"));
  expect(h.select).toHaveBeenCalledWith("coding", "personal");
  expect(h.put).toHaveBeenCalledWith(selected);
});
it("keeps navigation failures visible without leaving the current conversation", async () => {
  h.select.mockRejectedValue(new Error("Database unavailable"));
  render(<ProfileSelector />);
  fireEvent.change(screen.getByRole("combobox", { name: "Profile" }), {
    target: { value: "coding" },
  });
  expect(await screen.findByRole("alert")).toHaveTextContent("Database unavailable");
  expect(h.switch).not.toHaveBeenCalled();
});
it("ignores a late result after the user has selected another thread", async () => {
  let complete!: (value: ReturnType<typeof conversation>) => void;
  h.select.mockReturnValue(
    new Promise((resolve) => {
      complete = resolve;
    }),
  );
  const view = render(<ProfileSelector />);
  fireEvent.change(screen.getByRole("combobox", { name: "Profile" }), {
    target: { value: "coding" },
  });
  h.localId = "different-local";
  h.remoteId = "different-personal";
  view.rerender(<ProfileSelector />);
  await act(async () => complete(conversation({ id: "coding", profileId: "coding" })));
  expect(h.switch).not.toHaveBeenCalled();
});
