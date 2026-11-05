import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
const { check, auth, signIn, signOut } = vi.hoisted(() => ({
  check: vi.fn(),
  auth: vi.fn(),
  signIn: vi.fn(),
  signOut: vi.fn(),
}));
const signedOut = {
  configured: true,
  signedIn: false,
  email: null,
  message: "Sign in to access private updates.",
};
const signedIn = {
  configured: true,
  signedIn: true,
  email: "kevinjbridgelal@gmail.com",
  message: "Private updates are available for this account.",
};
vi.mock("@/lib/tauri", () => ({
  api: {
    getAppInfo: () => Promise.resolve({ version: "1" }),
    checkForUpdates: check,
    getUpdateAuth: auth,
    signInForUpdates: signIn,
    signOutForUpdates: signOut,
  },
  errorMessage: (e: Error) => e.message,
}));
vi.mock("./DataSettings", () => ({ DataSettings: () => null }));
import { AboutSettings } from "./AboutSettings";
beforeEach(() => {
  vi.clearAllMocks();
  auth.mockResolvedValue(signedIn);
  signIn.mockResolvedValue(signedIn);
  signOut.mockResolvedValue(signedOut);
});
it("checks separately, requires confirmation, and allows retry after an install failure", async () => {
  check.mockResolvedValue({ available: true, version: "2", message: "Available" });
  render(<AboutSettings />);
  await userEvent.click(screen.getByRole("button", { name: /check for updates/i }));
  expect(check).toHaveBeenLastCalledWith(false);
  await userEvent.click(await screen.findByRole("button", { name: /install update/i }));
  expect(check).toHaveBeenCalledTimes(1);
  check.mockRejectedValueOnce(new Error("Download interrupted"));
  await userEvent.click(screen.getByRole("button", { name: /confirm installation/i }));
  expect(check).toHaveBeenLastCalledWith(true);
  expect(await screen.findByRole("button", { name: /install update/i })).toBeEnabled();
});

it("requires Google sign-in before checking private updates and clears update state on sign-out", async () => {
  auth.mockResolvedValue(signedOut);
  check.mockResolvedValue({ available: true, version: "2", message: "Available" });
  render(<AboutSettings />);
  expect(await screen.findByRole("button", { name: /sign in with google/i })).toBeEnabled();
  expect(screen.getByRole("button", { name: /check for updates/i })).toBeDisabled();
  await userEvent.click(screen.getByRole("button", { name: /sign in with google/i }));
  expect(await screen.findByText("kevinjbridgelal@gmail.com")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: /check for updates/i }));
  await userEvent.click(await screen.findByRole("button", { name: /install update/i }));
  await userEvent.click(screen.getByRole("button", { name: /sign out/i }));
  expect(await screen.findByRole("button", { name: /sign in with google/i })).toBeEnabled();
  expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /install update/i })).not.toBeInTheDocument();
});

it("shows setup-required state without offering a nonfunctional Google sign-in", async () => {
  auth.mockResolvedValue({
    ...signedOut,
    configured: false,
    message: "Private updates are not set up for this build.",
  });
  render(<AboutSettings />);
  expect(
    await screen.findByText("Private updates are not set up for this build."),
  ).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /sign in with google/i })).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: /check for updates/i })).toBeDisabled();
});

it("can retry a failed sign-in status request without reopening settings", async () => {
  auth.mockRejectedValueOnce(new Error("Update service unavailable"));
  render(<AboutSettings />);
  expect(await screen.findByText("Update service unavailable")).toBeInTheDocument();
  auth.mockResolvedValue(signedOut);
  await userEvent.click(screen.getByRole("button", { name: /retry sign-in status/i }));
  expect(await screen.findByRole("button", { name: /sign in with google/i })).toBeEnabled();
  expect(screen.queryByText("Update service unavailable")).not.toBeInTheDocument();
});

it("can cancel Google sign-in and ignores a late success from that attempt", async () => {
  auth.mockResolvedValue(signedOut);
  let finish: (value: typeof signedIn) => void = () => {};
  signIn.mockReturnValue(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  render(<AboutSettings />);
  await userEvent.click(await screen.findByRole("button", { name: /sign in with google/i }));
  await userEvent.click(screen.getByRole("button", { name: /cancel sign-in/i }));
  expect(signOut).toHaveBeenCalledOnce();
  await act(async () => {
    finish(signedIn);
  });
  expect(await screen.findByRole("button", { name: /sign in with google/i })).toBeEnabled();
  expect(screen.queryByText("kevinjbridgelal@gmail.com")).not.toBeInTheDocument();
});
