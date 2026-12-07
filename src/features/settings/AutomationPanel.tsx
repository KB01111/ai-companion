import { useEffect, useState } from "react";
import { useAuiState } from "@assistant-ui/react";
import type { Action, ActionPreview, AutomationState, NativeTarget } from "@/bindings";
import { useWindowVisible } from "@/features/window-controls/window-state";
import { api, errorMessage, hasNativeBackend } from "@/lib/tauri";
import { unchanged } from "@/lib/unchanged";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";

export function AutomationPanel() {
  const owner = useAuiState((s) => s.threadListItem.remoteId);
  return <OwnedAutomationPanel key={owner ?? "none"} owner={owner ?? null} />;
}

function OwnedAutomationPanel({ owner }: { owner: string | null }) {
  const [state, setState] = useState<AutomationState | null>(null);
  const [targets, setTargets] = useState<NativeTarget[]>([]);
  const [selected, setSelected] = useState("");
  const [url, setUrl] = useState("");
  const [kind, setKind] = useState("click");
  const [element, setElement] = useState("");
  const [text, setText] = useState("");
  const [pending, setPending] = useState<ActionPreview | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const visible = useWindowVisible();
  useEffect(() => {
    if (!owner || !hasNativeBackend()) return;
    let active = true;
    const refresh = () =>
      api
        .automationState(owner)
        .then((v) => {
          if (active) setState(unchanged<AutomationState | null>(v));
        })
        .catch((e: unknown) => {
          if (active) setError(errorMessage(e));
        });
    void refresh();
    const timer = visible ? setInterval(() => void refresh(), 1000) : undefined;
    return () => {
      active = false;
      clearInterval(timer);
    };
  }, [owner, visible]);
  async function run(task: () => Promise<unknown>) {
    setBusy(true);
    setError("");
    try {
      await task();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }
  const control = (action: Parameters<typeof api.automationControl>[1]) =>
    owner
      ? api.automationControl(owner, action)
      : Promise.reject(new Error("Select a conversation first."));
  const o = state?.target?.observation;
  const browser = o?.location.startsWith("https://");
  function action(): Action {
    const type = browser ? kind : kind === "fill" ? "value" : "invoke";
    if (type === "navigate") return { type, url };
    if (type === "fill" || type === "value") return { type, element, text };
    return { type: type === "invoke" ? "invoke" : "click", element };
  }
  return (
    <section aria-label="Controlled automation" className="space-y-3 rounded-xl border p-4">
      <h3 className="font-medium">Controlled automation</h3>
      <p className="text-muted-foreground text-sm">
        Opt in for this chat. Targets expire after 15 minutes. Every action needs an exact approval
        and a fresh observation. Handle sign-in, passwords, payment and security prompts yourself.
      </p>
      {!owner ? (
        <p>Select a conversation first.</p>
      ) : (
        <>
          <p className="text-muted-foreground text-sm">
            Managed Chromium {state?.runtimeVersion}. Uses a fresh private session. Screenshots stay
            local here; nothing is sent to a vision service automatically.
          </p>
          {!state?.runtimeInstalled && (
            <Button disabled={busy} onClick={() => void run(() => control({ type: "install" }))}>
              Install optional browser runtime
            </Button>
          )}
          <label className="block text-sm">
            Browser URL
            <Input
              aria-label="Browser URL"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
              placeholder="https://example.com/docs"
            />
          </label>
          <div className="flex flex-wrap gap-2">
            <Button
              disabled={busy || !state?.runtimeInstalled || !url}
              onClick={() => void run(() => control({ type: "startBrowser", url }))}
            >
              Start private browser target
            </Button>
            <Button
              variant="outline"
              disabled={busy}
              onClick={() =>
                void run(async () => {
                  setTargets(await api.automationWindows(owner));
                  setSelected("");
                })
              }
            >
              Refresh Windows targets
            </Button>
          </div>
          {targets.length > 0 && (
            <div className="flex flex-wrap gap-2">
              <select
                aria-label="Windows target"
                className="bg-background min-w-0 flex-1 rounded border p-2"
                value={selected}
                onChange={(e) => setSelected(e.target.value)}
              >
                <option value="">Choose a window</option>
                {targets.map((t) => (
                  <option key={`${t.window}:${t.created}`} value={t.window}>
                    {t.title} · PID{t.pid} · {t.executable}
                  </option>
                ))}
              </select>
              <Button
                disabled={busy || !selected}
                onClick={() =>
                  void run(() =>
                    control({
                      type: "grantWindow",
                      target: targets.find((t) => t.window === selected)!,
                    }),
                  )
                }
              >
                Grant selected window
              </Button>
            </div>
          )}
          {state?.target && (
            <>
              <p className="break-all font-medium">{state.target.target}</p>
              <p className="text-muted-foreground text-sm">
                Grant expires in {state.target.expiresInSeconds}s. Native screenshots may be
                unavailable; no desktop capture is used.
              </p>
              <div className="flex gap-2">
                <Button
                  disabled={busy}
                  variant="outline"
                  onClick={() => void run(() => control({ type: "observe" }))}
                >
                  Observe selected target
                </Button>
                <Button
                  variant="destructive"
                  onClick={() => {
                    setPending(null);
                    void run(() => control({ type: "stop" }));
                  }}
                >
                  Stop and revoke
                </Button>
              </div>
              {o?.screenshot && (
                <img
                  className="max-h-72 rounded border object-contain"
                  alt="Selected automation target"
                  src={`data:image/png;base64,${o.screenshot}`}
                />
              )}
              {o && (
                <>
                  <p className="text-muted-foreground text-xs break-all">
                    Observation {o.revision}
                  </p>
                  <label className="block text-sm">
                    Action
                    <select
                      aria-label="Automation action"
                      className="bg-background ml-2 rounded border p-2"
                      value={kind}
                      onChange={(e) => {
                        setKind(e.target.value);
                        setPending(null);
                      }}
                    >
                      <option value="click">{browser ? "Click" : "Invoke"}</option>
                      <option value="fill">{browser ? "Insert text" : "Set value"}</option>
                      {browser && <option value="navigate">Navigate within this origin</option>}
                    </select>
                  </label>
                  <label className="block text-sm">
                    Observed element
                    <select
                      aria-label="Observed element"
                      className="bg-background block w-full rounded border p-2"
                      value={element}
                      onChange={(e) => {
                        setElement(e.target.value);
                        setPending(null);
                      }}
                    >
                      <option value="">Select a control</option>
                      {o.elements.map((e) => (
                        <option key={e.id} value={e.id}>
                          {e.role}: {e.label} · {e.id}
                        </option>
                      ))}
                    </select>
                  </label>
                  {kind === "fill" && (
                    <label className="block text-sm">
                      Exact action text
                      <Input
                        aria-label="Exact action text"
                        value={text}
                        onChange={(e) => {
                          setText(e.target.value);
                          setPending(null);
                        }}
                      />
                    </label>
                  )}
                  <Button
                    disabled={busy || (kind !== "navigate" && !element)}
                    onClick={() =>
                      void run(async () => {
                        setPending(await api.automationPreview(owner, action()));
                      })
                    }
                  >
                    Preview action
                  </Button>
                </>
              )}
              <ol aria-label="Automation history" className="text-muted-foreground text-sm">
                {state.target.history.map((h, i) => (
                  <li key={i}>{h}</li>
                ))}
              </ol>
            </>
          )}
          {pending && (
            <div
              role="region"
              aria-label="Exact automation approval"
              className="space-y-2 rounded border p-3"
            >
              <h4>{pending.preview.action}</h4>
              <p className="break-all">{pending.preview.target}</p>
              <dl>
                {pending.preview.params.map((p) => (
                  <div key={p.label}>
                    <dt className="text-muted-foreground text-sm">{p.label}</dt>
                    <dd className="whitespace-pre-wrap break-all">{p.value}</dd>
                  </div>
                ))}
              </dl>
              <p>{pending.preview.effect}</p>
              <Button
                disabled={busy}
                onClick={() =>
                  void run(async () => {
                    await control({
                      type: "decide",
                      id: pending.id,
                      hash: pending.hash,
                      approve: true,
                    });
                    setPending(null);
                    setText("");
                  })
                }
              >
                Approve exact action
              </Button>
              <Button
                variant="outline"
                disabled={busy}
                onClick={() =>
                  void run(async () => {
                    await control({
                      type: "decide",
                      id: pending.id,
                      hash: pending.hash,
                      approve: false,
                    });
                    setPending(null);
                  })
                }
              >
                Reject
              </Button>
            </div>
          )}
        </>
      )}
      {error && (
        <p role="alert" className="text-destructive text-sm">
          {error}
        </p>
      )}
    </section>
  );
}
