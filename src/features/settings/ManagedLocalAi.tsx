import { CheckCircleIcon as CheckCircle2 } from "@phosphor-icons/react/dist/csr/CheckCircle";
import { CircleNotchIcon as Loader2 } from "@phosphor-icons/react/dist/csr/CircleNotch";
import { useEffect, useState } from "react";

import type { LocalAiAction, LocalAiProgress, LocalAiStatus, LocalModelStatus } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { api, errorMessage } from "@/lib/tauri";
import { useWindowVisible } from "@/features/window-controls/window-state";

import { refreshProviders } from "./providers-store";

type Busy = "setUp" | "start" | "stop" | "repair" | "remove" | "gpu" | `model:${string}` | null;

/** Whole megabytes below a gigabyte, one decimal of gigabytes above. */
function formatBytes(bytes: number): string {
  if (bytes < 1_000_000_000) return `${Math.max(1, Math.round(bytes / 1_000_000))} MB`;
  return `${(bytes / 1_000_000_000).toFixed(1)} GB`;
}

function progressText(progress: LocalAiProgress, status: LocalAiStatus): string {
  const label = status.models.find((m) => m.id === progress.model)?.label ?? "the model";
  if (progress.phase === "starting") return `Loading ${label} into memory…`;
  const what = progress.phase === "server" ? "the server program" : label;
  const total = progress.totalBytes;
  const done = Math.min(progress.doneBytes, total);
  return total > 0
    ? `Downloading ${what}: ${formatBytes(done)} of ${formatBytes(total)}`
    : `Downloading ${what}…`;
}

function ProgressBar({ progress, status }: { progress: LocalAiProgress; status: LocalAiStatus }) {
  const determinate = progress.phase !== "starting" && progress.totalBytes > 0;
  const percent = determinate
    ? Math.min(100, Math.round((progress.doneBytes / progress.totalBytes) * 100))
    : null;
  const text = progressText(progress, status);
  return (
    <div className="space-y-1">
      <div
        role="progressbar"
        aria-label={text}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent ?? undefined}
        className="h-1.5 overflow-hidden rounded-full bg-muted"
      >
        <div
          className={
            percent === null
              ? "h-full w-1/3 animate-pulse rounded-full bg-primary"
              : "h-full rounded-full bg-primary transition-[width]"
          }
          style={percent === null ? undefined : { width: `${percent}%` }}
        />
      </div>
      <p className="text-xs text-muted-foreground">{text}</p>
    </div>
  );
}

/**
 * The optional one-click path for the Local AI provider: this app downloads a pinned llama.cpp
 * server and a pinned Unsloth GGUF model, checks both against checksums built into the app, and
 * runs them on this PC only. Hidden where there is no pinned build.
 */
export function ManagedLocalAi() {
  const [status, setStatus] = useState<LocalAiStatus | null>(null);
  const [busy, setBusy] = useState<Busy>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [confirmRemove, setConfirmRemove] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [choice, setChoice] = useState<string | null>(null);
  const [progress, setProgress] = useState<LocalAiProgress | null>(null);

  useEffect(() => {
    let live = true;
    void api
      .localAiStatus()
      .then((s) => {
        if (!live) return;
        setLoadError(null);
        setStatus(s);
        setProgress(s.progress);
      })
      .catch((e: unknown) => live && setLoadError(errorMessage(e)));
    return () => {
      live = false;
    };
  }, [attempt]);

  // While something downloads or loads, ask how far it is. A task that was started before this
  // panel was opened shows up the same way. Pause polling once the native window reports hidden.
  const visible = useWindowVisible();
  const working = busy !== null || progress !== null;
  const pollActive =
    working && (visible || document.documentElement.dataset.windowVisible === undefined);
  useEffect(() => {
    if (!pollActive) return;
    let live = true;
    const poll = () => {
      void api
        .localAiStatus()
        .then((s) => {
          if (!live) return;
          setProgress(s.progress);
          // A task that ended elsewhere leaves the panel in step with the real state.
          if (busy === null && s.progress === null) setStatus(s);
        })
        .catch(() => undefined);
    };
    const timer = window.setInterval(poll, 600);
    return () => {
      live = false;
      window.clearInterval(timer);
    };
  }, [pollActive, busy]);

  if (!status && loadError)
    return (
      <div role="alert" className="space-y-2 rounded-lg border p-3 text-xs">
        <p className="text-destructive">Could not check the local AI: {loadError}</p>
        <Button size="sm" variant="outline" onClick={() => setAttempt((n) => n + 1)}>
          Try again
        </Button>
      </div>
    );
  if (!status?.supported) return null;

  async function run(kind: NonNullable<Busy>, action: LocalAiAction, done: string | null) {
    setBusy(kind);
    setError(null);
    setNote(null);
    setConfirmRemove(false);
    try {
      const next = await api.localAiAction(action);
      setStatus(next);
      setNote(done);
      await refreshProviders();
    } catch (e) {
      setError(errorMessage(e));
      await api
        .localAiStatus()
        .then(setStatus)
        .catch(() => undefined);
    } finally {
      setBusy(null);
      setProgress(null);
    }
  }
  const cancel = () => void api.localAiCancel().catch(() => undefined);

  const models = status.models;
  const selected = models.find((m) => m.selected) ?? null;
  const picked =
    models.find((m) => m.id === choice) ?? models.find((m) => m.recommended) ?? models[0];
  const spinner = (kind: NonNullable<Busy>) =>
    busy === kind && <Loader2 className="animate-spin" />;
  const idle = busy === null && progress === null;

  const modelRow = (model: LocalModelStatus) => (
    <li
      key={model.id}
      className="flex flex-wrap items-center justify-between gap-2 rounded-md border px-2 py-1.5"
    >
      <div className="min-w-0">
        <p className="text-xs font-medium">
          {model.label}
          {model.recommended && (
            <span className="ml-1.5 font-normal text-muted-foreground">recommended</span>
          )}
          {model.selected && (
            <CheckCircle2 className="ml-1.5 inline size-3.5 text-success" aria-label="In use" />
          )}
        </p>
        <p className="text-xs text-muted-foreground">
          {formatBytes(model.sizeBytes)} · about {model.memoryGb} GB of memory · {model.license}
          {model.partial && " · partly downloaded"}
        </p>
      </div>
      <div className="flex gap-1.5">
        {model.downloaded ? (
          <>
            {!model.selected && (
              <Button
                size="sm"
                variant="outline"
                disabled={!idle}
                aria-label={`Use ${model.label}`}
                onClick={() =>
                  void run(
                    `model:${model.id}`,
                    { type: "useModel", model: model.id },
                    `Now using ${model.label}.`,
                  )
                }
              >
                {spinner(`model:${model.id}`)} Use
              </Button>
            )}
            <Button
              size="sm"
              variant="ghost"
              className="text-muted-foreground hover:text-destructive"
              disabled={!idle}
              aria-label={`Delete ${model.label}`}
              onClick={() =>
                void run(
                  `model:${model.id}`,
                  { type: "removeModel", model: model.id },
                  `Deleted ${model.label}.`,
                )
              }
            >
              Delete
            </Button>
          </>
        ) : (
          <Button
            size="sm"
            variant="outline"
            disabled={!idle}
            aria-label={`${model.partial ? "Continue downloading" : "Download"} ${model.label}`}
            onClick={() =>
              void run(
                `model:${model.id}`,
                { type: "installModel", model: model.id },
                `${model.label} is downloaded. Choose Use to run it.`,
              )
            }
          >
            {spinner(`model:${model.id}`)} {model.partial ? "Continue" : "Download"}
          </Button>
        )}
      </div>
    </li>
  );

  return (
    <div className="space-y-2 rounded-lg border p-3" role="group" aria-label="Local AI on this PC">
      {!status.configured ? (
        <>
          <p className="text-xs text-muted-foreground">
            This app downloads llama.cpp {status.serverVersion} ({formatBytes(status.serverBytes)})
            and one of Unsloth&apos;s open models, checks each against a checksum built into this
            app, and runs them so only this PC can reach them. Nothing is downloaded until you
            choose this.
          </p>
          <fieldset className="space-y-1.5" disabled={!idle}>
            <legend className="sr-only">Model to download</legend>
            {models.map((model) => (
              <label
                key={model.id}
                className="flex cursor-pointer items-start gap-2 rounded-md border px-2 py-1.5 has-[:checked]:border-primary"
              >
                <input
                  type="radio"
                  name="local-ai-model"
                  className="mt-0.5"
                  checked={picked?.id === model.id}
                  onChange={() => setChoice(model.id)}
                />
                <span className="min-w-0 text-xs">
                  <span className="font-medium">
                    {model.label} · {formatBytes(model.sizeBytes)}
                    {model.recommended && (
                      <span className="ml-1.5 font-normal text-muted-foreground">recommended</span>
                    )}
                    {model.downloaded && (
                      <span className="ml-1.5 font-normal text-success">already downloaded</span>
                    )}
                  </span>
                  <span className="block text-muted-foreground">
                    {model.description} Needs about {model.memoryGb} GB of memory.
                  </span>
                </span>
              </label>
            ))}
          </fieldset>
          {progress ? (
            <div className="flex items-end gap-2">
              <div className="flex-1">
                <ProgressBar progress={progress} status={status} />
              </div>
              <Button size="sm" variant="outline" onClick={cancel}>
                Cancel
              </Button>
            </div>
          ) : (
            <Button
              size="sm"
              disabled={!idle || !picked}
              onClick={() =>
                picked &&
                void run(
                  "setUp",
                  { type: "setUp", model: picked.id },
                  "Installed and running. Choose Local AI in the model picker to chat with it.",
                )
              }
            >
              {spinner("setUp")} {busy === "setUp" ? "Setting up…" : "Set up for me"}
            </Button>
          )}
        </>
      ) : (
        <>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <p className="text-xs">
              <span className={status.running ? "text-success" : "text-muted-foreground"}>
                {status.running ? "Running on this PC" : "Stopped"}
              </span>
              <span className="text-muted-foreground">
                {" "}
                · llama.cpp {status.serverVersion}
                {selected ? ` · ${selected.label}` : ""}
              </span>
            </p>
            <div className="flex gap-2">
              {status.damaged ? (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={!idle}
                  onClick={() => void run("repair", { type: "repair" }, "Repaired and running.")}
                >
                  {spinner("repair")} Repair
                </Button>
              ) : status.running ? (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={!idle}
                  onClick={() => void run("stop", { type: "stop" }, null)}
                >
                  {spinner("stop")} Stop
                </Button>
              ) : (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={!idle || !selected}
                  onClick={() =>
                    void run("start", { type: status.installed ? "start" : "repair" }, null)
                  }
                >
                  {spinner("start")} Start
                </Button>
              )}
              <Button
                size="sm"
                variant="ghost"
                className="text-muted-foreground hover:text-destructive"
                disabled={!idle}
                onClick={() =>
                  confirmRemove
                    ? void run("remove", { type: "remove" }, "Removed.")
                    : setConfirmRemove(true)
                }
              >
                {spinner("remove")} {confirmRemove ? "Confirm remove" : "Remove"}
              </Button>
            </div>
          </div>
          {progress && (
            <div className="flex items-end gap-2">
              <div className="flex-1">
                <ProgressBar progress={progress} status={status} />
              </div>
              <Button size="sm" variant="outline" onClick={cancel}>
                Cancel
              </Button>
            </div>
          )}
          {status.damaged && (
            <p role="status" className="text-xs text-muted-foreground">
              The installed server does not match the checksum built into this app, so it will not
              start. Repair downloads it again and keeps your models.
            </p>
          )}
          {!selected && !status.damaged && (
            <p role="status" className="text-xs text-muted-foreground">
              No model is chosen. Download one below, then choose Use.
            </p>
          )}
          {confirmRemove && (
            <p role="status" className="text-xs text-muted-foreground">
              This deletes the server and every downloaded model from this PC.
            </p>
          )}
          <ul className="space-y-1.5" aria-label="Models">
            {models.map(modelRow)}
          </ul>
          <div className="flex items-center justify-between gap-2">
            <label htmlFor="local-ai-gpu" className="text-xs">
              Use the graphics card
              <span className="block text-muted-foreground">
                Faster on most PCs. Turn it off if the model fails to load or the PC stutters.
              </span>
            </label>
            <Switch
              id="local-ai-gpu"
              checked={status.gpu}
              disabled={!idle}
              onCheckedChange={(enabled) =>
                void run(
                  "gpu",
                  { type: "setGpu", enabled },
                  enabled ? "Using the graphics card." : "Using the processor only.",
                )
              }
            />
          </div>
        </>
      )}
      {error && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
      {note && !error && (
        <p role="status" className="text-xs text-success">
          {note}
        </p>
      )}
    </div>
  );
}
