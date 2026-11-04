import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
const open = vi.hoisted(() => vi.fn().mockResolvedValue(undefined));
vi.mock("@/lib/tauri", () => ({ api: { openExternal: open } }));
import { SourcePanel } from "./SourcePanel";
it("shows a local knowledge citation without an unusable external-link button", () => {
  render(
    <SourcePanel
      sources={[
        {
          id: "k",
          title: "manual.txt — passage 1",
          url: "helios-knowledge:owned",
          excerpt: "Local evidence",
        },
      ]}
    />,
  );
  expect(screen.getByText("Local project knowledge")).toBeInTheDocument();
  expect(screen.getByText("Local evidence")).toBeInTheDocument();
  expect(screen.queryByRole("button")).not.toBeInTheDocument();
});
it("renders persisted source provenance and opens only an explicit source button", () => {
  render(
    <SourcePanel
      sources={[
        {
          id: "source",
          title: "Owned source",
          url: "https://example.com/evidence",
          excerpt: "Useful evidence",
          retrievedAt: 1762185000000,
        },
      ]}
    />,
  );
  expect(screen.getByText("Sources (1)")).toBeInTheDocument();
  expect(screen.getByText("Useful evidence")).toBeInTheDocument();
  expect(screen.getByText(/Retrieved/)).toBeInTheDocument();
  expect(document.querySelector("img")).toBeNull();
  expect(open).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Owned source" }));
  expect(open).toHaveBeenCalledWith("https://example.com/evidence");
});
