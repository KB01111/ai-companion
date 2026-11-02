import { render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
vi.mock("@assistant-ui/react", () => ({
  useAuiState: (select: (state: unknown) => unknown) =>
    select({ threadListItem: { remoteId: "c" } }),
}));
import { ContextNotice } from "./ContextNotice";
import { contextNotices } from "./context-notices";
it("shows native fallback and omission notices for the active conversation", () => {
  contextNotices.set({ c: { contextWindow: 4096, fallback: true, omittedMessages: 4 } });
  render(<ContextNotice />);
  expect(screen.getByRole("status")).toHaveTextContent("4096-token fallback");
  expect(screen.getByRole("status")).toHaveTextContent("Older messages omitted from model context");
});
