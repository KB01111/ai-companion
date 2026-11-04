import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
const m = vi.hoisted(() => ({
  status: vi.fn(),
  install: vi.fn(),
  run: vi.fn(),
  page: vi.fn(),
  versions: vi.fn(),
  read: vi.fn(),
  revise: vi.fn(),
  export: vi.fn(),
  pick: vi.fn(),
}));
vi.mock("@assistant-ui/react", () => ({
  useAui: () => ({ threadListItem: () => ({ getState: () => ({ remoteId: "chat" }) }) }),
  useAuiState: (f: (s: unknown) => unknown) => f({ threadListItem: { remoteId: "chat" } }),
}));
vi.mock("@/lib/tauri", () => ({
  api: {
    analysisRuntimeStatus: m.status,
    installAnalysisRuntime: m.install,
    analysisAction: m.run,
    artifactPage: m.page,
    artifactVersions: m.versions,
    readAsset: m.read,
    reviseArtifact: m.revise,
    exportAsset: m.export,
    pickAsset: m.pick,
  },
  errorMessage: String,
}));
import { AnalysisControls, ArtifactInspector } from "./AnalysisControls";
import { closedTemporaryChats } from "@/runtime/temporary-lifecycle";
const artifact = {
  id: "doc",
  version: 1,
  title: "Report",
  asset: {
    id: "asset",
    conversationId: "chat",
    projectId: null,
    sha256: "a".repeat(64),
    mime: "text/plain",
    size: 5,
    filename: "report.html",
    provenance: "sandboxed-python-analysis",
  },
};
beforeEach(() => {
  closedTemporaryChats.set(new Set());
  vi.clearAllMocks();
  m.status.mockResolvedValue({
    installed: false,
    usable: false,
    supported: true,
    guidance: "Install optional runtime",
    downloadBytes: 62_363_800,
    packages: [],
  });
  m.install.mockResolvedValue("install-job");
  m.run.mockResolvedValue("job");
  m.page.mockResolvedValue({ items: [], nextCursor: null });
  m.versions.mockResolvedValue([artifact]);
  m.read.mockResolvedValue(Array.from(new TextEncoder().encode("hello")));
  m.revise.mockResolvedValue("edit-job");
});
it("downloads only after explicit installation and exposes sandbox guidance", async () => {
  render(<AnalysisControls />);
  expect(m.status).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Analysis and artifacts" }));
  await screen.findByText(/Install optional runtime/);
  expect(m.install).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Install optional analysis runtime" }));
  await waitFor(() => expect(m.install).toHaveBeenCalledTimes(1));
});
it("runs selected outputs independently of model tools and paginates artifacts", async () => {
  m.status.mockResolvedValue({ installed: true, usable: true, supported: true, packages: [] });
  m.page
    .mockResolvedValueOnce({ items: [artifact], nextCursor: "doc" })
    .mockResolvedValue({ items: [], nextCursor: null });
  render(<AnalysisControls />);
  fireEvent.click(screen.getByRole("button", { name: "Analysis and artifacts" }));
  await screen.findByRole("button", { name: "Run sandboxed analysis" });
  fireEvent.change(screen.getByLabelText("Python code"), { target: { value: "print('hello')" } });
  fireEvent.click(screen.getByRole("button", { name: "Run sandboxed analysis" }));
  await waitFor(() =>
    expect(m.run).toHaveBeenCalledWith(
      "chat",
      expect.objectContaining({
        code: "print('hello')",
        outputs: [{ filename: "report.md", artifactId: null, baseVersion: null }],
      }),
    ),
  );
  fireEvent.click(screen.getByRole("button", { name: "Load more artifacts" }));
  await waitFor(() => expect(m.page).toHaveBeenLastCalledWith("chat", "doc", false));
});
it("renders HTML as inert source, saves with explicit base version and restores immutably", async () => {
  m.read.mockResolvedValue(
    Array.from(
      new TextEncoder().encode(
        '<script>window.__TAURI_INTERNALS__.invoke("secret")</script><img src="https://evil.test/x"><form action="https://evil.test">x</form><meta http-equiv="refresh" content="0;https://evil.test"><iframe src="https://evil.test"></iframe>',
      ),
    ),
  );
  render(<ArtifactInspector artifact={artifact} />);
  fireEvent.click(screen.getByRole("button", { name: "Inspect Report" }));
  await screen.findByLabelText("Artifact text");
  expect(document.body.querySelector("iframe,img,script,form,meta,a")).toBeNull();
  expect(screen.getByText(/HTML is shown as inert source/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Save new version" }));
  await waitFor(() =>
    expect(m.revise).toHaveBeenCalledWith("chat", "doc", 1, {
      type: "text",
      value: expect.any(String),
    }),
  );
  fireEvent.click(screen.getByRole("button", { name: "Restore as new version" }));
  await waitFor(() =>
    expect(m.revise).toHaveBeenCalledWith("chat", "doc", 1, { type: "restore", value: 1 }),
  );
});
it("keeps failed package compatibility separate from installed files and disables Run", async () => {
  m.status.mockResolvedValue({
    installed: true,
    usable: false,
    supported: true,
    packages: [],
    guidance: "Required package preflight failed: _ctypes under strict process-container policy",
  });
  render(<AnalysisControls />);
  fireEvent.click(screen.getByRole("button", { name: "Analysis and artifacts" }));
  await screen.findByText(/_ctypes under strict/);
  expect(screen.getByRole("button", { name: "Run sandboxed analysis" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Recheck compatibility" })).toBeEnabled();
  expect(m.run).not.toHaveBeenCalled();
});
it("binary document edits send selected input plus current owner/version contract", async () => {
  m.status.mockResolvedValue({ installed: true, usable: true, supported: true, packages: [] });
  const binary = {
    ...artifact,
    asset: {
      ...artifact.asset,
      mime: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
      filename: "report.docx",
    },
  };
  m.versions.mockResolvedValue([binary]);
  render(<ArtifactInspector artifact={binary} />);
  fireEvent.click(screen.getByRole("button", { name: "Inspect Report" }));
  await screen.findByLabelText("Python edit code");
  fireEvent.change(screen.getByLabelText("Python edit code"), {
    target: { value: "# edit using python-docx" },
  });
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "Run Python edit as new version" })).toBeEnabled(),
  );
  fireEvent.click(screen.getByRole("button", { name: "Run Python edit as new version" }));
  await waitFor(() =>
    expect(m.run).toHaveBeenCalledWith(
      "chat",
      expect.objectContaining({
        inputIds: ["asset"],
        outputs: [{ filename: "report.docx", artifactId: "doc", baseVersion: 1 }],
      }),
    ),
  );
});
it("temporary close prevents a delayed artifact read from resurrecting source", async () => {
  let resolve!: (value: number[]) => void;
  m.read.mockReturnValue(
    new Promise<number[]>((r) => {
      resolve = r;
    }),
  );
  const temporary = {
    ...artifact,
    asset: { ...artifact.asset, conversationId: "temporary-private" },
  };
  m.versions.mockResolvedValue([temporary]);
  render(<ArtifactInspector artifact={temporary} />);
  fireEvent.click(screen.getByRole("button", { name: "Inspect Report" }));
  await waitFor(() => expect(m.read).toHaveBeenCalled());
  act(() => closedTemporaryChats.set(new Set(["temporary-private"])));
  await act(async () => {
    resolve(Array.from(new TextEncoder().encode("private source")));
  });
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  expect(screen.queryByDisplayValue("private source")).not.toBeInTheDocument();
});
