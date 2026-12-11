import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, expect, it } from "vitest";

import { settingsDialogStore } from "@/features/window-controls/window-state";
import { workspacePageStore } from "@/features/workspace/workspace-page";

import { WorkspaceRail } from "./WorkspaceRail";

beforeEach(() => {
  workspacePageStore.set("chat");
  settingsDialogStore.set({ open: false, section: "general" });
});

it("lists the workspace pages and marks the current one", () => {
  render(<WorkspaceRail />);
  expect(screen.getByRole("button", { name: "Chat" })).toHaveAttribute("aria-current", "page");
  expect(screen.getByRole("button", { name: "Deployments" })).not.toHaveAttribute("aria-current");
  expect(screen.getByRole("button", { name: "DevOps" })).toBeInTheDocument();
});

it("opens a page, closing settings first", () => {
  settingsDialogStore.set({ open: true, section: "agent" });
  render(<WorkspaceRail />);
  fireEvent.click(screen.getByRole("button", { name: "Deployments" }));
  expect(workspacePageStore.get()).toBe("deployments");
  expect(settingsDialogStore.get().open).toBe(false);
  expect(screen.getByRole("button", { name: "Deployments" })).toHaveAttribute(
    "aria-current",
    "page",
  );
});

it("shows no page as current while settings is open", () => {
  workspacePageStore.set("devops");
  settingsDialogStore.set({ open: true, section: "general" });
  render(<WorkspaceRail />);
  expect(screen.getByRole("button", { name: "DevOps" })).not.toHaveAttribute("aria-current");
});
