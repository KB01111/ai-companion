import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const check = vi.fn();
const install = vi.fn();
vi.mock("@/lib/tauri", () => ({
  api: { checkGithubUpdate: () => check(), installGithubUpdate: () => install() },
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
    await waitFor(() => expect(install).toHaveBeenCalledTimes(1));
  });

  it("offers no install when up to date", async () => {
    check.mockResolvedValue({
      available: false,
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
