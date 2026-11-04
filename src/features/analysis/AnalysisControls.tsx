import { useAui, useAuiState } from "@assistant-ui/react";
import { useEffect, useRef, useState } from "react";
import { CodeIcon } from "@phosphor-icons/react/dist/csr/Code";
import type { ArtifactVersion, AssetRef, AnalysisRuntimeStatus } from "@/bindings";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from "@/components/ui/dialog";
import { api, errorMessage } from "@/lib/tauri";
import { closedTemporaryChats } from "@/runtime/temporary-lifecycle";

const field = "mt-1 w-full rounded border bg-background p-2 text-sm";
function useOwnerAlive(owner: string | undefined) {
  const alive = useRef(true);
  useEffect(() => {
    alive.current = !owner || !closedTemporaryChats.get().has(owner);
    const off = closedTemporaryChats.subscribe(() => {
      if (owner && closedTemporaryChats.get().has(owner)) alive.current = false;
    });
    return () => {
      alive.current = false;
      off();
    };
  }, [owner]);
  return alive;
}

export function AnalysisControls() {
  const selected = useAuiState((s) => s.threadListItem.remoteId);
  return <AnalysisWorkspace key={selected ?? "new"} selected={selected} />;
}
function AnalysisWorkspace({ selected }: { selected: string | undefined }) {
  const aui = useAui();
  const alive = useOwnerAlive(selected);
  const [open, setOpen] = useState(false);
  const [status, setStatus] = useState<AnalysisRuntimeStatus>();
  const [code, setCode] = useState(
    "from pathlib import Path\nPath(output_dir, 'report.md').write_text('# Analysis\\n', encoding='utf-8')",
  );
  const [output, setOutput] = useState("report.md");
  const [seconds, setSeconds] = useState(60);
  const [inputs, setInputs] = useState<AssetRef[]>([]);
  const [items, setItems] = useState<ArtifactVersion[]>([]);
  const [cursor, setCursor] = useState<string | null>(null);
  const [error, setError] = useState<string>();
  const [message, setMessage] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [notices, setNotices] = useState<string>();
  const active = () => alive.current && (!selected || !closedTemporaryChats.get().has(selected));
  async function owner() {
    const item = aui.threadListItem();
    return item.getState().remoteId ?? (await item.initialize()).remoteId;
  }
  async function page(after: string | null = null) {
    const id = await owner();
    const result = await api.artifactPage(id, after, false);
    if (active() && aui.threadListItem().getState().remoteId === id) {
      setItems((old) => (after ? [...old, ...result.items] : result.items));
      setCursor(result.nextCursor);
    }
  }
  function action(work: () => Promise<unknown>) {
    setError(undefined);
    setBusy(true);
    void work()
      .catch((e) => {
        if (active()) setError(errorMessage(e));
      })
      .finally(() => {
        if (active()) setBusy(false);
      });
  }
  async function refresh() {
    const next = await api.analysisRuntimeStatus();
    if (active()) setStatus(next);
    await page();
  }
  useEffect(
    () =>
      closedTemporaryChats.subscribe(() => {
        if (selected && closedTemporaryChats.get().has(selected)) {
          setOpen(false);
          setInputs([]);
          setItems([]);
          setCode("");
          setError(undefined);
          setMessage(undefined);
        }
      }),
    [selected],
  );
  return (
    <>
      <Button
        type="button"
        variant="ghost"
        size="sm"
        className="h-7 rounded-full px-2.5 text-xs text-muted-foreground"
        aria-label="Analysis and artifacts"
        onClick={() => {
          setOpen(true);
          action(refresh);
        }}
      >
        <CodeIcon className="size-4" />
        <span>Analysis</span>
      </Button>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent className="inset-y-0 left-auto right-0 top-0 h-dvh max-h-dvh translate-x-0 translate-y-0 overflow-y-auto rounded-none sm:max-w-2xl">
          <DialogHeader>
            <DialogTitle>Analysis and artifacts</DialogTitle>
            <DialogDescription>
              Run reviewed Python locally in a Windows process container. Network is blocked. Only
              selected inputs, the approved chat workspace (read-only) and private scratch are
              available. Progress and Stop appear below the composer in either window.
            </DialogDescription>
          </DialogHeader>
          <Button variant="outline" disabled={busy} onClick={() => action(refresh)}>
            Refresh runtime and artifacts
          </Button>
          {status && (
            <>
              {!status.supported && (
                <p role="status">
                  This computer does not support the required Windows process container. Analysis
                  cannot run here.
                </p>
              )}
              {status.guidance && <p role="status">{status.guidance}</p>}
              {!status.installed && (
                <p className="text-sm">
                  Optional download: {Math.ceil(status.downloadBytes / 1024 / 1024)} MiB. Includes
                  pandas, matplotlib, openpyxl, python-docx, python-pptx and reportlab. The runtime
                  is excluded from chat backups; reinstall it after moving to another computer.
                </p>
              )}
              <Button
                disabled={busy || !status.supported}
                onClick={() =>
                  action(async () => {
                    await api.installAnalysisRuntime();
                    if (active())
                      setMessage(
                        "Runtime installation / compatibility check started. Refresh after the shared operation completes.",
                      );
                  })
                }
              >
                {status.installed ? "Recheck compatibility" : "Install optional analysis runtime"}
              </Button>
              {status.installed && !status.usable && (
                <p role="status">
                  Runtime files are installed. Analysis is unavailable until required package
                  compatibility passes under the strict sandbox policy. Artifact text editing and
                  downloads remain available.
                </p>
              )}
              <details
                onToggle={(e) => {
                  if (e.currentTarget.open && !notices)
                    void import("../../../ANALYSIS-RUNTIME-NOTICES.txt?raw")
                      .then((m) => {
                        if (active()) setNotices(m.default);
                      })
                      .catch((e) => {
                        if (active()) setError(errorMessage(e));
                      });
                }}
              >
                <summary>Optional runtime packages and licenses</summary>
                <p className="text-xs">{status.packages.join(", ")}</p>
                <pre className="max-h-48 overflow-auto whitespace-pre-wrap text-xs">
                  {notices ?? "Loading bundled license texts…"}
                </pre>
              </details>
            </>
          )}
          <label>
            Python code
            <textarea
              aria-label="Python code"
              className={`${field} min-h-48 font-mono`}
              value={code}
              maxLength={100000}
              onChange={(e) => setCode(e.target.value)}
            />
          </label>
          <p className="text-xs text-muted-foreground">
            inputs maps attachment IDs to staged file paths. Save selected files in output_dir.
            workspace is this chat’s approved read-only folder or None. No packages can be installed
            during a run.
          </p>
          <div className="flex flex-wrap gap-2">
            <Button
              variant="outline"
              disabled={busy}
              onClick={() =>
                action(async () => {
                  const id = await owner();
                  const asset = await api.pickAsset(id);
                  if (asset && active() && aui.threadListItem().getState().remoteId === id)
                    setInputs((old) =>
                      old.some((a) => a.id === asset.id) ? old : [...old, asset],
                    );
                })
              }
            >
              Select input file
            </Button>
            {inputs.map((a) => (
              <Button
                key={a.id}
                variant="ghost"
                size="sm"
                onClick={() => setInputs((old) => old.filter((x) => x.id !== a.id))}
              >
                {a.filename} · Remove
              </Button>
            ))}
          </div>
          {inputs.length > 0 && (
            <pre className="text-xs whitespace-pre-wrap">
              {inputs.map((a) => `${a.id}: ${a.filename}`).join("\n")}
            </pre>
          )}
          <label>
            Selected output filenames (one per line)
            <textarea
              aria-label="Selected output filenames"
              className={field}
              value={output}
              onChange={(e) => setOutput(e.target.value)}
            />
          </label>
          <label>
            Time limit (seconds)
            <input
              aria-label="Time limit"
              className={field}
              type="number"
              min={1}
              max={120}
              value={seconds}
              onChange={(e) => setSeconds(Number(e.target.value))}
            />
          </label>
          <p className="text-xs text-muted-foreground">
            Limits: 2 GiB memory, one process, 32 MiB collected outputs. Scratch growth is monitored
            and stopped at 128 MiB or 512 entries; this is a stop policy, not a disk quota. Failed
            jobs do not publish outputs. CSV/XLSX, PNG charts, DOCX/PPTX/PDF, Markdown and code
            files are supported.
          </p>
          <Button
            disabled={busy || !status?.usable || !status.supported || !code.trim()}
            onClick={() =>
              action(async () => {
                const id = await owner();
                await api.analysisAction(id, {
                  code,
                  inputIds: inputs.map((a) => a.id),
                  outputs: output
                    .split(/\r?\n/)
                    .map((s) => s.trim())
                    .filter(Boolean)
                    .map((filename) => ({ filename, artifactId: null, baseVersion: null })),
                  timeoutSeconds: seconds,
                });
                if (active())
                  setMessage("Analysis started. Refresh artifacts when the operation completes.");
              })
            }
          >
            Run sandboxed analysis
          </Button>
          <section aria-label="Chat artifacts">
            <h3 className="font-medium">Artifacts</h3>
            {items.map((a) => (
              <div key={a.id} className="my-2 rounded border p-2 text-sm">
                <p>
                  {a.title} · Version {a.version}
                </p>
                <ArtifactInspector artifact={a} />
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => action(() => api.exportAsset(a.asset.conversationId, a.asset.id))}
                >
                  Download {a.asset.filename}
                </Button>
              </div>
            ))}
            {cursor && (
              <Button variant="outline" disabled={busy} onClick={() => action(() => page(cursor))}>
                Load more artifacts
              </Button>
            )}
          </section>
          {message && <p role="status">{message}</p>}
          {error && (
            <p role="alert" className="text-destructive">
              {error}
            </p>
          )}
        </DialogContent>
      </Dialog>
    </>
  );
}

export function ArtifactInspector({ artifact }: { artifact: ArtifactVersion }) {
  const owner = artifact.asset.conversationId;
  const alive = useOwnerAlive(owner);
  const [open, setOpen] = useState(false);
  const [versions, setVersions] = useState<ArtifactVersion[]>([]);
  const [selected, setSelected] = useState(artifact);
  const [base, setBase] = useState(artifact.version);
  const [text, setText] = useState("");
  const [error, setError] = useState<string>();
  const [message, setMessage] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [preview, setPreview] = useState<string>();
  const generation = useRef(0);
  const panelOpen = useRef(false);
  const [moreVersions, setMoreVersions] = useState(false);
  const [python, setPython] = useState("");
  const [status, setStatus] = useState<AnalysisRuntimeStatus>();
  const active = () => panelOpen.current && alive.current && !closedTemporaryChats.get().has(owner);
  const editable = selected.asset.mime === "text/plain" && selected.asset.size <= 200000;
  async function show(version: ArtifactVersion) {
    const request = ++generation.current;
    setSelected(version);
    setText("");
    setPreview(undefined);
    if (version.asset.mime === "text/plain" && version.asset.size <= 200000) {
      const bytes = await api.readAsset(owner, version.asset.id, 0);
      if (active() && request === generation.current)
        setText(new TextDecoder("utf-8", { fatal: true }).decode(new Uint8Array(bytes)));
    } else if (version.asset.mime.startsWith("image/")) {
      const bytes = await api.readAssetPreview(owner, version.asset.id);
      if (active() && request === generation.current)
        setPreview(URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: "image/png" })));
    }
  }
  useEffect(
    () => () => {
      generation.current++;
    },
    [],
  );
  useEffect(
    () => () => {
      if (preview) URL.revokeObjectURL(preview);
    },
    [preview],
  );
  useEffect(
    () =>
      closedTemporaryChats.subscribe(() => {
        if (closedTemporaryChats.get().has(owner)) {
          generation.current++;
          setOpen(false);
          setText("");
          setVersions([]);
          setPreview(undefined);
          setMessage(undefined);
          setError(undefined);
        }
      }),
    [owner],
  );
  function action(work: () => Promise<unknown>) {
    setError(undefined);
    setBusy(true);
    void work()
      .catch((e) => {
        if (active()) setError(errorMessage(e));
      })
      .finally(() => {
        if (active()) setBusy(false);
      });
  }
  async function refresh() {
    const result = await api.artifactVersions(owner, artifact.id, null);
    if (active()) {
      setVersions(result);
      setMoreVersions(result.length === 40);
      if (result[0]) {
        setBase(result[0].version);
        await show(result[0]);
      }
    }
  }
  async function revise(revision: Parameters<typeof api.reviseArtifact>[3]) {
    await api.reviseArtifact(owner, artifact.id, base, revision);
    if (active())
      setMessage(
        "Operation started. Refresh versions after it completes; the original bytes and message stay preserved.",
      );
  }
  return (
    <>
      <Button
        variant="outline"
        size="sm"
        aria-label={`Inspect ${artifact.title}`}
        onClick={() => {
          panelOpen.current = true;
          setOpen(true);
          action(async () => {
            await refresh();
            const result = await api.analysisRuntimeStatus();
            if (active()) setStatus(result);
          });
        }}
      >
        Inspect / edit
      </Button>
      <Dialog
        open={open}
        onOpenChange={(v) => {
          panelOpen.current = v;
          setOpen(v);
          if (!v) {
            generation.current++;
            setText("");
            setPreview(undefined);
            setPython("");
          }
        }}
      >
        <DialogContent className="inset-y-0 left-auto right-0 top-0 h-dvh max-h-dvh translate-x-0 translate-y-0 overflow-y-auto rounded-none sm:max-w-2xl">
          <DialogHeader>
            <DialogTitle>{artifact.title}</DialogTitle>
            <DialogDescription>
              Immutable artifact versions in this chat. Saving or restoring creates a new version.
              Concurrent changes in another window require a refresh.
            </DialogDescription>
          </DialogHeader>
          <Button variant="outline" disabled={busy} onClick={() => action(refresh)}>
            Refresh versions
          </Button>
          <label>
            Version
            <select
              aria-label="Artifact version"
              className={field}
              value={selected.version}
              onChange={(e) => {
                const version = versions.find((v) => v.version === Number(e.target.value));
                if (version) action(() => show(version));
              }}
            >
              {versions.map((v) => (
                <option key={v.version} value={v.version}>
                  Version {v.version}
                </option>
              ))}
            </select>
          </label>
          {moreVersions && (
            <Button
              variant="ghost"
              disabled={busy}
              onClick={() =>
                action(async () => {
                  const more = await api.artifactVersions(
                    owner,
                    artifact.id,
                    versions.at(-1)!.version,
                  );
                  if (active()) {
                    setVersions((old) => [...old, ...more]);
                    setMoreVersions(more.length === 40);
                  }
                })
              }
            >
              Load older versions
            </Button>
          )}
          {selected.asset.filename.toLowerCase().endsWith(".html") && (
            <p>
              HTML is shown as inert source. Scripts, navigation, remote resources and app access
              are never activated.
            </p>
          )}
          {editable ? (
            <label>
              Artifact text
              <textarea
                aria-label="Artifact text"
                disabled={busy}
                className={`${field} min-h-72 font-mono`}
                value={text}
                maxLength={200000}
                onChange={(e) => setText(e.target.value)}
              />
            </label>
          ) : preview ? (
            <img src={preview} alt={selected.title} className="max-h-96 object-contain" />
          ) : (
            <p>
              Preview unavailable for this format. Download-only; use sandboxed Python to edit a
              document and select it as a new version.
            </p>
          )}
          {editable && (
            <Button
              disabled={busy || !text}
              onClick={() => action(() => revise({ type: "text", value: text }))}
            >
              Save new version
            </Button>
          )}
          <Button
            variant="outline"
            disabled={busy}
            onClick={() => action(() => revise({ type: "restore", value: selected.version }))}
          >
            Restore as new version
          </Button>
          <Button
            variant="outline"
            disabled={busy}
            onClick={() => action(() => api.exportAsset(owner, selected.asset.id))}
          >
            Download version
          </Button>
          {!editable && (
            <>
              <p className="text-xs">
                Edit this version using Python. Read inputs[&quot;{selected.asset.id}&quot;] and
                write the edited file to output_dir / {selected.asset.filename}. Saving checks
                current base version {base}.
              </p>
              <label>
                Python edit code
                <textarea
                  aria-label="Python edit code"
                  className={`${field} min-h-40 font-mono`}
                  value={python}
                  maxLength={100000}
                  onChange={(e) => setPython(e.target.value)}
                />
              </label>
              <Button
                disabled={busy || !status?.usable || !status.supported || !python.trim()}
                onClick={() =>
                  action(async () => {
                    await api.analysisAction(owner, {
                      code: python,
                      inputIds: [selected.asset.id],
                      outputs: [
                        {
                          filename: selected.asset.filename,
                          artifactId: artifact.id,
                          baseVersion: base,
                        },
                      ],
                      timeoutSeconds: 60,
                    });
                    if (active())
                      setMessage(
                        "Versioned analysis started. Refresh after the operation completes.",
                      );
                  })
                }
              >
                Run Python edit as new version
              </Button>
              {status && !status.usable && (
                <p role="status">
                  Analysis runtime compatibility has not passed under the strict sandbox policy.
                  Text editing, restore and downloads are available independently.
                </p>
              )}
            </>
          )}
          {message && <p role="status">{message}</p>}
          {error && (
            <p role="alert" className="text-destructive">
              {error}
            </p>
          )}
        </DialogContent>
      </Dialog>
    </>
  );
}
