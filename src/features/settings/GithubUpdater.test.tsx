import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

const check = vi.fn();
const install = vi.fn();
vi.mock("@/lib/tauri", () => ({
  api: {
    checkGithubUpdate: () => check(),
    installGithubUpdate: (identity: string) => install(identity),
  },
  errorMessage: (e: unknown) => String(e),
}));
vi.mock("@/features/notices/notice-store", () => ({ notify: vi.fn() }));

import { GithubUpdater } from "./GithubUpdater";

describe("GithubUpdater", () => {
  beforeEach(() => {
    check.mockReset();
    install.mockReset();
  });

  it("installs nothing until the user confirms", async () => {
    check.mockResolvedValue({
      available: true,
      releaseIdentity: "42:v9.9.9:43:44",
      version: "9.9.9",
      notes: "fixes",
      message: "Version 9.9.9 is available.",
    });
    install.mockResolvedValue(null);
    render(<GithubUpdater />);
    fireEvent.click(screen.getByRole("button", { name: /check github/i }));
    fireEvent.click(await screen.findByRole("button", { name: /install 9\.9\.9/i }));
    expect(install).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: /download, install and restart/i }));
    await waitFor(() => expect(install).toHaveBeenCalledExactlyOnceWith("42:v9.9.9:43:44"));
  });

  it("focuses Cancel, restores Install, and requires a fresh check for a replaced release", async () => {
    const user = userEvent.setup();
    check.mockResolvedValue({
      available: true,
      releaseIdentity: "42:v9.9.9:43:44",
      version: "9.9.9",
      notes: null,
      message: "Version 9.9.9 is available.",
    });
    install.mockRejectedValueOnce(
      Object.assign(new Error("Check GitHub again."), { code: "not_found" }),
    );
    render(<GithubUpdater />);
    const checkButton = screen.getByRole("button", { name: /check github/i });
    const installButton = () => screen.getByRole("button", { name: /install 9\.9\.9/i });
    await user.click(checkButton);
    await user.click(await screen.findByRole("button", { name: /install 9\.9\.9/i }));
    expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(installButton()).toHaveFocus();
    await user.keyboard("{Enter}");
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(installButton()).toHaveFocus();
    await user.keyboard("{Enter}");
    await user.click(screen.getByRole("button", { name: /download, install and restart/i }));
    await waitFor(() => expect(installButton()).toHaveFocus());
    await user.keyboard("{Enter}");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    await user.click(checkButton);
    await user.click(installButton());
    expect(screen.getByRole("alertdialog")).toBeInTheDocument();
    expect(install).toHaveBeenCalledTimes(1);
  });

  it("offers no install when up to date", async () => {
    check.mockResolvedValue({
      available: false,
      releaseIdentity: null,
      version: null,
      notes: null,
      message: "You are on the latest release.",
    });
    render(<GithubUpdater />);
    fireEvent.click(screen.getByRole("button", { name: /check github/i }));
    expect(await screen.findByText("You are on the latest release.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /install/i })).toBeNull();
  });
});
