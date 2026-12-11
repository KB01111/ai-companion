import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";

import { api } from "@/lib/tauri";
import { DokployConnectCard } from "./DokployConnectCard";

vi.mock("@/lib/tauri", () => ({
  api: { integrationAction: vi.fn(), listCapabilityJobs: vi.fn() },
  errorMessage: (error: Error) => error.message,
}));

function job(id: string, status: "running" | "completed" | "failed", error: string | null = null) {
  return {
    id,
    status,
    error,
    capability: "mcp-setup",
    conversationId: null,
    progress: 0,
    result: null,
    updatedAt: 0,
  };
}

function submit() {
  render(<DokployConnectCard connection={{ state: "missing" }} onChanged={vi.fn()} />);
  fireEvent.change(screen.getByLabelText("MCP endpoint"), {
    target: { value: "https://owned.example/mcp" },
  });
  fireEvent.change(screen.getByLabelText("API key"), { target: { value: "public-fixture-key" } });
  fireEvent.click(screen.getByRole("button", { name: "Connect" }));
}

beforeEach(() => vi.resetAllMocks());

it("waits for the credential save before requesting scoped discovery", async () => {
  const action = vi.mocked(api.integrationAction);
  const jobs = vi.mocked(api.listCapabilityJobs);
  let saved = false;
  action.mockResolvedValueOnce("save").mockResolvedValueOnce("discover");
  jobs.mockImplementation(async () => [
    job("save", saved ? "completed" : "running"),
    job("discover", "completed"),
  ]);
  submit();

  await waitFor(() => expect(jobs).toHaveBeenCalled());
  expect(action).toHaveBeenCalledTimes(1);
  expect(action).toHaveBeenCalledWith(
    expect.objectContaining({ type: "save", key: "public-fixture-key" }),
  );
  saved = true;
  await waitFor(() =>
    expect(action).toHaveBeenLastCalledWith({
      type: "discoverDokploy",
      id: expect.any(String),
    }),
  );
  await waitFor(() => expect(screen.getByLabelText("API key")).toHaveValue(""));
});

it("shows a failed native save and leaves discovery unstarted", async () => {
  vi.mocked(api.integrationAction).mockResolvedValue("save");
  vi.mocked(api.listCapabilityJobs).mockResolvedValue([
    job("save", "failed", "Credential write failed"),
  ]);
  submit();
  expect(await screen.findByRole("alert")).toHaveTextContent("Credential write failed");
  expect(api.integrationAction).toHaveBeenCalledTimes(1);
  expect(screen.getByLabelText("API key")).toHaveValue("");
});
