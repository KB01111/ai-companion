import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
const h = vi.hoisted(() => ({
  accountProxyStatus: vi.fn(),
  accountProxyAction: vi.fn(),
  listProviders: vi.fn(),
}));
vi.mock("@/lib/tauri", () => ({
  api: h,
  errorMessage: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));
import { ManagedAccounts } from "./ManagedAccounts";

const fresh = {
  supported: true,
  version: "8.0.67",
  downloadBytes: 25_888_258,
  installed: false,
  configured: false,
  running: false,
  port: null,
  signedIn: [] as string[],
};
const running = { ...fresh, installed: true, configured: true, running: true, port: 8317 };

beforeEach(() => {
  Object.values(h).forEach((fn) => fn.mockReset());
  h.listProviders.mockResolvedValue([]);
  h.accountProxyStatus.mockResolvedValue(fresh);
});

it("says what one-click setup downloads, then installs and offers the account sign-ins", async () => {
  h.accountProxyAction.mockResolvedValue(running);
  render(<ManagedAccounts />);
  expect(await screen.findByText(/version 8\.0\.67 \(26 MB\)/)).toBeInTheDocument();
  expect(screen.getByText(/Nothing is downloaded until you choose this/)).toBeInTheDocument();
  expect(h.accountProxyAction).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole("button", { name: "Set up for me" }));
  expect(h.accountProxyAction).toHaveBeenCalledWith({ type: "setUp" });
  expect(await screen.findByText("Running on this PC")).toBeInTheDocument();
  expect(h.listProviders).toHaveBeenCalled();
  for (const name of ["ChatGPT", "Claude", "Grok", "Meta AI"])
    expect(screen.getByRole("button", { name: `Sign in to ${name}` })).toBeInTheDocument();
});

it("opens the chosen service's sign-in and marks it once a sign-in is saved", async () => {
  h.accountProxyStatus.mockResolvedValue(running);
  h.accountProxyAction.mockResolvedValue({ ...running, signedIn: ["xai"] });
  render(<ManagedAccounts />);
  await userEvent.click(await screen.findByRole("button", { name: "Sign in to Grok" }));
  expect(h.accountProxyAction).toHaveBeenCalledWith({ type: "signIn", service: "grok" });
  expect(
    await screen.findByRole("button", { name: "Grok: signed in. Sign in again" }),
  ).toBeInTheDocument();
  expect(screen.getByRole("status")).toHaveTextContent("Signed in to Grok");
  expect(screen.getByRole("button", { name: "Sign in to Claude" })).toBeInTheDocument();
});

it("shows why an action failed and re-reads the real state", async () => {
  h.accountProxyStatus.mockResolvedValue({ ...running, running: false });
  h.accountProxyAction.mockRejectedValue(new Error("Port 8317 may be in use by another program."));
  render(<ManagedAccounts />);
  await userEvent.click(await screen.findByRole("button", { name: "Start" }));
  expect(h.accountProxyAction).toHaveBeenCalledWith({ type: "start" });
  expect(await screen.findByRole("alert")).toHaveTextContent("Port 8317 may be in use");
  expect(screen.getByText("Stopped")).toBeInTheDocument();
  expect(h.accountProxyStatus).toHaveBeenCalledTimes(2);
});

it("removes the server and its sign-ins only after a second, explained click", async () => {
  h.accountProxyStatus.mockResolvedValue(running);
  h.accountProxyAction.mockResolvedValue(fresh);
  render(<ManagedAccounts />);
  await userEvent.click(await screen.findByRole("button", { name: "Remove" }));
  expect(h.accountProxyAction).not.toHaveBeenCalled();
  expect(screen.getByText(/every account sign-in saved in it/)).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Confirm remove" }));
  expect(h.accountProxyAction).toHaveBeenCalledWith({ type: "remove" });
  expect(await screen.findByRole("button", { name: "Set up for me" })).toBeInTheDocument();
});

it("stays out of the way where there is no pinned build", async () => {
  h.accountProxyStatus.mockResolvedValue({ ...fresh, supported: false });
  const { container } = render(<ManagedAccounts />);
  await waitFor(() => expect(h.accountProxyStatus).toHaveBeenCalled());
  expect(container).toBeEmptyDOMElement();
});

it("offers repair, not start, when the installed server fails its checksum", async () => {
  h.accountProxyStatus.mockResolvedValue({ ...running, running: false, damaged: true });
  h.accountProxyAction.mockResolvedValue(running);
  render(<ManagedAccounts />);
  expect(await screen.findByText(/does not match the checksum/)).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Start" })).not.toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Repair" }));
  expect(h.accountProxyAction).toHaveBeenCalledWith({ type: "repair" });
  expect(await screen.findByText("Running on this PC")).toBeInTheDocument();
});

it("shows a failed first status check and lets the user try again", async () => {
  h.accountProxyStatus.mockRejectedValueOnce(new Error("backend unavailable"));
  h.accountProxyStatus.mockResolvedValue(fresh);
  render(<ManagedAccounts />);
  expect(await screen.findByRole("alert")).toHaveTextContent("backend unavailable");
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("button", { name: "Set up for me" })).toBeInTheDocument();
});
