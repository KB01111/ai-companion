import { useCallback, useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { DiffView } from "@/features/approvals/DiffView";
import { useWindowVisible } from "@/features/window-controls/window-state";
import { api, errorMessage } from "@/lib/tauri";
import { unchanged } from "@/lib/unchanged";
import type { ConversationSummary, Schedule, ScheduleAction, ScheduleState } from "@/bindings";

export function ScheduledWork({ manage = false }: { manage?: boolean }) {
  const [state, setState] = useState<ScheduleState>({ schedules: [], runs: [], active: [] }),
    [error, setError] = useState(""),
    [busy, setBusy] = useState(false),
    [chats, setChats] = useState<ConversationSummary[]>([]),
    [edit, setEdit] = useState<Schedule | null>(null);
  const [chat, setChat] = useState(""),
    [title, setTitle] = useState(""),
    [prompt, setPrompt] = useState(""),
    [interval, setIntervalMinutes] = useState(60);
  const visible = useWindowVisible();
  const refresh = useCallback(async () => {
    if (typeof api.scheduleState !== "function") return;
    try {
      setState(unchanged(await api.scheduleState()));
    } catch (e) {
      setError(errorMessage(e));
    }
  }, []);
  useEffect(() => {
    let disposed = false;
    const load = async () => {
      if (disposed) return;
      await refresh();
    };
    void load();
    const timer = visible ? setInterval(() => void load(), 2000) : undefined;
    if (manage && typeof api.listConversations === "function")
      void api
        .listConversations()
        .then((v) => {
          if (!disposed) setChats(v.filter((c) => !c.id.startsWith("temporary-") && !c.archived));
        })
        .catch((e) => setError(errorMessage(e)));
    return () => {
      disposed = true;
      clearInterval(timer);
    };
  }, [manage, refresh, visible]);
  async function action(value: ScheduleAction) {
    setBusy(true);
    setError("");
    try {
      await api.scheduleAction(value);
      await refresh();
      return true;
    } catch (e) {
      setError(errorMessage(e));
      return false;
    } finally {
      setBusy(false);
    }
  }
  const actionable = state.schedules.filter((s) => s.catchUp),
    approvals = state.active.flatMap((r) =>
      r.approvals.filter((p) => p.type === "tool.approval_required").map((p) => ({ run: r, ...p })),
    ),
    recent = state.runs.slice(0, 10);
  if (!manage && !actionable.length && !approvals.length) return null;
  return (
    <aside aria-label="Scheduled work" className="space-y-3 border-t p-3 text-sm">
      <h3 className="font-medium">Scheduled work</h3>
      {manage && (
        <p className="text-muted-foreground">
          Runs only while Helios AI or its tray is running. Missed work offers one catch-up.
          External actions always require exact approval; interrupted or uncertain runs pause the
          schedule for inspection.
        </p>
      )}
      {(manage ? state.schedules : actionable).map((s) => (
        <div key={s.id} className="space-y-2 rounded-lg border p-3">
          <p>
            {s.title} · {s.paused ? "Paused" : "Enabled"} · every {s.intervalMinutes} minutes
          </p>
          <p className="text-xs text-muted-foreground">
            Next: {new Date(s.nextAt).toLocaleString()}
          </p>
          <div className="flex flex-wrap gap-2">
            {s.catchUp && !s.paused && (
              <>
                <Button
                  size="sm"
                  disabled={busy}
                  onClick={() => void action({ type: "catchUp", id: s.id })}
                >
                  Run one catch-up
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={busy}
                  onClick={() => void action({ type: "skip", id: s.id })}
                >
                  Skip missed work
                </Button>
              </>
            )}
            {manage && (
              <>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={busy}
                  onClick={() => void action({ type: "pause", id: s.id, paused: !s.paused })}
                >
                  {s.paused ? "Resume schedule" : "Pause schedule"}
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={busy}
                  onClick={() => {
                    setEdit(s);
                    setChat(s.conversationId);
                    setTitle(s.title);
                    setPrompt(s.prompt);
                    setIntervalMinutes(s.intervalMinutes);
                  }}
                >
                  Edit schedule
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={busy}
                  onClick={() => void action({ type: "cancel", id: s.id })}
                >
                  Cancel active work
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={busy}
                  onClick={() => void action({ type: "delete", id: s.id })}
                >
                  Delete schedule
                </Button>
              </>
            )}
          </div>
        </div>
      ))}
      {approvals.map((p) => (
        <div key={p.approvalId} className="space-y-2 rounded-lg border p-3">
          <p className="font-medium">Scheduled action needs approval</p>
          <p>
            {p.preview.action}: {p.preview.target}
          </p>
          <p>{p.preview.effect}</p>
          {p.preview.params.map((f, i) => (
            <p key={i} className="whitespace-pre-wrap break-words">
              {f.label}: {f.value}
            </p>
          ))}
          {p.preview.diff && (
            <>
              <DiffView diff={p.preview.diff} />
              {p.preview.diff.truncated && (
                <p className="text-xs text-muted-foreground">
                  Not all changes are shown. Reject this action and request a smaller change to
                  review the full content.
                </p>
              )}
            </>
          )}
          <p className="text-xs text-muted-foreground">
            Approve this exact action once. Expires {new Date(p.expiresAt).toLocaleTimeString()}.
          </p>
          {(["approve", "reject"] as const).map((decision) => (
            <Button
              key={decision}
              size="sm"
              variant={decision === "approve" ? "default" : "outline"}
              disabled={busy}
              onClick={() =>
                void action({
                  type: "decide",
                  id: p.run.runId,
                  approvalId: p.approvalId,
                  toolCallId: p.toolCallId,
                  paramsHash: p.paramsHash,
                  decision,
                })
              }
            >
              {decision === "approve" ? "Approve scheduled action" : "Reject scheduled action"}
            </Button>
          ))}
        </div>
      ))}
      {manage && (
        <>
          <form
            className="space-y-3 rounded-lg border p-3"
            onSubmit={(e) => {
              e.preventDefault();
              const schedule: Schedule = {
                id: edit?.id ?? crypto.randomUUID(),
                conversationId: chat,
                title,
                prompt,
                intervalMinutes: interval,
                nextAt: edit?.nextAt ?? Date.now() + 60000,
                paused: edit?.paused ?? false,
                catchUp: edit?.catchUp ?? false,
                ownerWindow: "main",
              };
              void action({ type: "save", schedule }).then((saved) => {
                if (!saved) return;
                setEdit(null);
                setTitle("");
                setPrompt("");
              });
            }}
          >
            <label className="block">
              Saved conversation
              <select
                required
                className="mt-1 block w-full rounded border bg-background p-2"
                value={chat}
                onChange={(e) => setChat(e.target.value)}
              >
                <option value="">Choose a saved chat</option>
                {chats.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.title}
                  </option>
                ))}
              </select>
            </label>
            <label className="block">
              Schedule title
              <input
                required
                maxLength={100}
                className="mt-1 block w-full rounded border bg-background p-2"
                value={title}
                onChange={(e) => setTitle(e.target.value)}
              />
            </label>
            <label className="block">
              Scheduled prompt
              <textarea
                required
                maxLength={16000}
                className="mt-1 block w-full rounded border bg-background p-2"
                value={prompt}
                onChange={(e) => setPrompt(e.target.value)}
              />
            </label>
            <label className="block">
              Interval in minutes
              <input
                type="number"
                required
                min={1}
                max={525600}
                className="ml-2 rounded border bg-background p-2"
                value={interval}
                onChange={(e) => setIntervalMinutes(Number(e.target.value))}
              />
            </label>
            <p className="text-xs text-muted-foreground">
              New schedules first run in one minute and use this chat's current model and preset. No
              interface-only tools run in the background.
            </p>
            <Button size="sm" type="submit" disabled={busy}>
              {edit ? "Save schedule" : "Create schedule"}
            </Button>
          </form>
          <h4 className="font-medium">Run history</h4>
          {recent.map((r) => (
            <p key={r.id}>
              {state.schedules.find((s) => s.id === r.scheduleId)?.title ?? "Scheduled run"} ·{" "}
              {r.status} · {new Date(r.createdAt).toLocaleString()}
            </p>
          ))}
          <p className="text-xs text-muted-foreground">
            Read results in the owning saved conversation. Inspect external state before resuming an
            interrupted or uncertain action.
          </p>
        </>
      )}
      {error && <p role="alert">{error}</p>}
    </aside>
  );
}
