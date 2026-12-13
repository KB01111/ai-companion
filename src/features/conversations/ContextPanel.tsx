import { useEffect, useState } from "react";
import { useAui, useAuiState } from "@assistant-ui/react";
import type {
  ChatConfig,
  ContextAction,
  ContextState,
  MemoryKind,
  Preset,
  ProviderId,
} from "@/bindings";
import { api, errorMessage } from "@/lib/tauri";
import { SlidersHorizontalIcon } from "@phosphor-icons/react/dist/csr/SlidersHorizontal";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { Dialog, DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { ComposerTool } from "@/components/chat/ComposerMoreMenu";
import { putConversation } from "./conversation-store";
import { PROVIDER_ORDER } from "@/features/settings/providers-store";
import { resolveThreadOwner } from "@/runtime/thread-owner";
import { historyRevision } from "@/runtime/shared-state";
import { useStoreSelector } from "@/lib/store";
import { closedTemporaryChats } from "@/runtime/temporary-lifecycle";
import { ProfileEditor } from "@/features/profiles/ProfileEditor";
import { MemoryTransfers } from "@/features/profiles/MemoryTransfers";
import { CodingWorkspacePanel } from "@/features/profiles/CodingWorkspacePanel";
import { LegacyPiInspector } from "./LegacyPiInspector";
import { nativePrimeRuntime } from "@/runtime/native-runtime";

const blankPreset: Preset = {
  id: "",
  name: "",
  instructions: "",
  tools: [],
  provider: null,
  model: null,
  knowledgeIds: [],
};
const interfaceTools = [
  "propose_memory",
  "generate_image",
  "edit_image",
  "run_python_analysis",
  "python_repl",
  "app_set_theme",
  "app_set_window_mode",
  "app_open_settings",
  "app_new_conversation",
  "app_rename_conversation",
];
const memoryCategories = ["fact", "preference", "project", "workflow"] as const;

/** Both native windows share this composer control and the same authoritative commands. */
export function ContextPanel() {
  const threadKey = useAuiState((s) => s.threadListItem.id);
  const selected = useAuiState((s) => s.threadListItem.remoteId);
  return <ContextEditor key={threadKey} selected={selected} />;
}
function ContextEditor({ selected }: { selected: string | undefined }) {
  const aui = useAui();
  const temporary = selected?.startsWith("temporary-") ?? false;
  const [open, setOpen] = useState(false);
  const [data, setData] = useState<ContextState>();
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [name, setName] = useState("");
  const [instructions, setInstructions] = useState("");
  const [preset, setPreset] = useState<Preset>(blankPreset);
  const [tools, setTools] = useState<string[]>([]);
  const [memory, setMemory] = useState("");
  const [scope, setScope] = useState("chat");
  const [memoryCategory, setMemoryCategory] = useState("all");
  const [edits, setEdits] = useState<Record<string, { body: string; revision: number }>>({});
  const revision = useStoreSelector(historyRevision, (n) => n);
  const prime = useStoreSelector(nativePrimeRuntime, (enabled) => enabled);
  useEffect(
    () =>
      closedTemporaryChats.subscribe(() => {
        if (selected && closedTemporaryChats.get().has(selected)) {
          setData(undefined);
          setOpen(false);
        }
      }),
    [selected],
  );
  const owner = () => resolveThreadOwner(aui, selected);
  useEffect(() => {
    if (!open || !selected) return;
    let alive = true;
    void Promise.all([api.getContext(selected), api.listTools()])
      .then(([state, registered]) => {
        if (alive && !closedTemporaryChats.get().has(selected)) {
          setData(state);
          setTools([...registered.map((t) => t.name), ...interfaceTools]);
        }
      })
      .catch((e) => {
        if (alive) setError(errorMessage(e));
      });
    return () => {
      alive = false;
    };
  }, [open, selected, revision]);
  async function act(action: ContextAction, propagate = false): Promise<ContextState | undefined> {
    setBusy(true);
    setError(undefined);
    try {
      const id = await owner();
      const state = await api.editContext(id, action);
      setData(state);
      putConversation(await api.getConversation(id));
      return state;
    } catch (e) {
      setError(errorMessage(e));
      if (propagate) throw e;
      return undefined;
    } finally {
      setBusy(false);
    }
  }
  async function configure(patch: Partial<ChatConfig>) {
    if (data) await act({ type: "configure", config: { ...data.config, ...patch } });
  }
  const project = data?.projects.find((p) => p.id === data.config.projectId);
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      {/* A temporary chat says so in the composer; otherwise the panel lives in the "+" menu. */}
      {temporary ? (
        <Button
          variant="ghost"
          size="sm"
          className="composer-chip h-7 gap-1.5 rounded-full px-2.5 text-xs font-normal text-muted-foreground hover:text-foreground"
          aria-label="Chat context"
          title="Temporary chat: not saved to history. Open chat context"
          onClick={() => setOpen(true)}
        >
          <SlidersHorizontalIcon className="size-4" />
          <span>Temporary</span>
        </Button>
      ) : (
        <ComposerTool
          label="Chat context"
          menuLabel="Chat context and memory"
          icon={<SlidersHorizontalIcon className="size-4" />}
          onClick={() => setOpen(true)}
        />
      )}
      <DialogContent
        aria-describedby={undefined}
        className="max-h-[85vh] overflow-y-auto sm:max-w-2xl"
      >
        <DialogHeader>
          <DialogTitle>Chat context</DialogTitle>
        </DialogHeader>
        <div className="space-y-5 text-sm">
          <div className="flex flex-wrap gap-2">
            <Button
              disabled={busy}
              onClick={() => {
                setBusy(true);
                void api
                  .createTemporaryChat()
                  .then((c) => {
                    putConversation(c);
                    setOpen(false);
                    return aui.threads().switchToThread(c.id);
                  })
                  .catch((e) => setError(errorMessage(e)))
                  .finally(() => setBusy(false));
              }}
            >
              New temporary chat
            </Button>
            {data?.temporary && (
              <Button
                variant="outline"
                onClick={() => {
                  void api
                    .closeTemporaryChats()
                    .then(() => setOpen(false))
                    .catch((e) => setError(errorMessage(e)));
                }}
              >
                Close temporary chats
              </Button>
            )}
          </div>
          {data?.temporary && (
            <p>
              Temporary chat: transcripts, attachments and results are discarded on close. Memories
              and project knowledge are disabled.
            </p>
          )}
          {!selected && (
            <Button
              onClick={() => {
                void owner()
                  .then((id) => api.getContext(id))
                  .then(setData)
                  .catch((e) => setError(errorMessage(e)));
              }}
            >
              Set up this chat
            </Button>
          )}
          {data && (
            <>
              {prime && !data.temporary && selected && (
                <LegacyPiInspector conversationId={selected} />
              )}
              {!data.temporary && data.profile?.id === "coding" && selected && (
                <CodingWorkspacePanel key={selected} conversationId={selected} />
              )}
              {!data.temporary && data.profile && (
                <ProfileEditor
                  key={`${data.profile.id}:${data.profile.revision}`}
                  profile={data.profile}
                  tools={tools}
                  busy={busy}
                  save={act}
                />
              )}
              {!data.temporary && data.profile && (
                <MemoryTransfers
                  key={`transfers:${data.profile.id}:${data.profile.revision}`}
                  profile={data.profile}
                  busy={busy}
                  preview={async (kind, enabled) =>
                    api.previewMemoryTransfer(await owner(), kind, enabled)
                  }
                  apply={(action) => act(action, true)}
                />
              )}
              <p className="text-xs text-muted-foreground">
                Model capacity: {data.metadata.contextWindow ?? 4096} tokens ·{" "}
                {data.metadata.source}. Vision:{" "}
                {data.metadata.vision ? "supported" : "use configured vision service"}. Permissions
                always come from backend approvals and the selected workspace.
              </p>
              <label className="grid gap-1">
                Chat instructions
                <Textarea
                  value={data.config.instructions}
                  maxLength={16000}
                  onChange={(e) =>
                    setData({ ...data, config: { ...data.config, instructions: e.target.value } })
                  }
                />
              </label>
              <Button
                disabled={busy}
                onClick={() => void configure({ instructions: data.config.instructions })}
              >
                Save chat instructions
              </Button>
              {data.metadata.reasoningLevels.length > 0 && (
                <label className="grid gap-1">
                  Reasoning effort
                  <select
                    value={data.config.reasoning ?? ""}
                    onChange={(e) => void configure({ reasoning: e.target.value || null })}
                  >
                    <option value="">Provider default</option>
                    {data.metadata.reasoningLevels.map((level) => (
                      <option key={level}>{level}</option>
                    ))}
                  </select>
                </label>
              )}
              {!data.temporary && (
                <>
                  <section className="space-y-2 border-t pt-3">
                    <h3 className="font-medium">Projects</h3>
                    <label className="grid gap-1">
                      Project
                      <select
                        value={data.config.projectId ?? ""}
                        onChange={(e) => void configure({ projectId: e.target.value || null })}
                      >
                        <option value="">No project</option>
                        {data.projects.map((p) => (
                          <option value={p.id} key={p.id}>
                            {p.title}
                          </option>
                        ))}
                      </select>
                    </label>
                    <label className="grid gap-1">
                      Project name
                      <Input
                        value={name}
                        maxLength={200}
                        onChange={(e) => setName(e.target.value)}
                      />
                    </label>
                    <label className="grid gap-1">
                      Project instructions
                      <Textarea
                        value={instructions}
                        maxLength={16000}
                        onChange={(e) => setInstructions(e.target.value)}
                      />
                    </label>
                    <div className="flex gap-2">
                      <Button
                        disabled={busy || !name.trim()}
                        onClick={() => {
                          void act({
                            type: "saveProject",
                            id: null,
                            title: name,
                            instructions,
                          }).then(async (next) => {
                            const created = next?.projects.find(
                              (p) => !data.projects.some((old) => old.id === p.id),
                            );
                            if (created) await configure({ projectId: created.id });
                          });
                        }}
                      >
                        Create project
                      </Button>
                      {project && (
                        <>
                          <Button
                            variant="outline"
                            onClick={() => {
                              setName(project.title);
                              setInstructions(project.instructions);
                            }}
                          >
                            Load project for editing
                          </Button>
                          <Button
                            disabled={busy || !name.trim()}
                            onClick={() =>
                              void act({
                                type: "saveProject",
                                id: project.id,
                                title: name,
                                instructions,
                              })
                            }
                          >
                            Save project
                          </Button>
                          <Button
                            variant="outline"
                            disabled={busy}
                            onClick={() => void act({ type: "deleteProject", id: project.id })}
                          >
                            Delete project
                          </Button>
                        </>
                      )}
                    </div>
                    {project && (
                      <>
                        <p className="text-xs text-muted-foreground">
                          Knowledge is authorized for chats in {project.title}. It grants no access
                          to files on your computer.
                        </p>
                        <Button
                          disabled={busy}
                          onClick={() => {
                            setBusy(true);
                            void owner()
                              .then(async (id) => {
                                const asset = await api.pickAsset(id);
                                if (asset) await act({ type: "addKnowledge", assetId: asset.id });
                              })
                              .catch((e) => setError(errorMessage(e)))
                              .finally(() => setBusy(false));
                          }}
                        >
                          Add knowledge file
                        </Button>
                        {data.knowledge.map((k) => (
                          <div className="flex items-center justify-between gap-2" key={k.id}>
                            <span>{k.filename}</span>
                            <Button
                              variant="ghost"
                              disabled={busy}
                              onClick={() => void act({ type: "removeKnowledge", id: k.id })}
                            >
                              Remove
                            </Button>
                          </div>
                        ))}
                      </>
                    )}
                  </section>
                  <section className="space-y-2 border-t pt-3">
                    <h3 className="font-medium">Assistant presets</h3>
                    <label className="grid gap-1">
                      Active preset
                      <select
                        value={data.config.presetId ?? ""}
                        onChange={(e) => void configure({ presetId: e.target.value || null })}
                      >
                        <option value="">Default assistant</option>
                        {data.presets.map((p) => (
                          <option key={p.id} value={p.id}>
                            {p.name}
                          </option>
                        ))}
                      </select>
                    </label>
                    <label className="grid gap-1">
                      Edit preset
                      <select
                        value={preset.id}
                        onChange={(e) =>
                          setPreset(
                            data.presets.find((p) => p.id === e.target.value) ?? blankPreset,
                          )
                        }
                      >
                        <option value="">New preset</option>
                        {data.presets.map((p) => (
                          <option key={p.id} value={p.id}>
                            {p.name}
                          </option>
                        ))}
                      </select>
                    </label>
                    <label className="grid gap-1">
                      Preset name
                      <Input
                        value={preset.name}
                        maxLength={200}
                        onChange={(e) => setPreset({ ...preset, name: e.target.value })}
                      />
                    </label>
                    <label className="grid gap-1">
                      Preset instructions
                      <Textarea
                        value={preset.instructions}
                        maxLength={16000}
                        onChange={(e) => setPreset({ ...preset, instructions: e.target.value })}
                      />
                    </label>
                    <label className="grid gap-1">
                      Preferred provider
                      <select
                        value={preset.provider ?? ""}
                        onChange={(e) =>
                          setPreset({
                            ...preset,
                            provider: (e.target.value || null) as ProviderId | null,
                            model: e.target.value ? (preset.model ?? "") : null,
                          })
                        }
                      >
                        <option value="">Keep chat model</option>
                        {PROVIDER_ORDER.map((p) => (
                          <option key={p}>{p}</option>
                        ))}
                      </select>
                    </label>
                    {preset.provider && (
                      <label className="grid gap-1">
                        Preferred model
                        <Input
                          value={preset.model ?? ""}
                          maxLength={200}
                          onChange={(e) => setPreset({ ...preset, model: e.target.value })}
                        />
                      </label>
                    )}
                    <fieldset>
                      <legend>Allowed tools</legend>
                      <div className="grid grid-cols-2 gap-1">
                        {tools.map((tool) => (
                          <label className="flex gap-2 text-xs" key={tool}>
                            <input
                              type="checkbox"
                              checked={preset.tools.includes(tool)}
                              onChange={(e) =>
                                setPreset({
                                  ...preset,
                                  tools: e.target.checked
                                    ? [...preset.tools, tool]
                                    : preset.tools.filter((t) => t !== tool),
                                })
                              }
                            />
                            {tool}
                          </label>
                        ))}
                      </div>
                    </fieldset>
                    {data.knowledge.length > 0 && (
                      <fieldset>
                        <legend>Knowledge references (empty uses project retrieval)</legend>
                        {data.knowledge.map((k) => (
                          <label className="flex gap-2" key={k.id}>
                            <input
                              type="checkbox"
                              checked={preset.knowledgeIds.includes(k.id)}
                              onChange={(e) =>
                                setPreset({
                                  ...preset,
                                  knowledgeIds: e.target.checked
                                    ? [...preset.knowledgeIds, k.id]
                                    : preset.knowledgeIds.filter((id) => id !== k.id),
                                })
                              }
                            />
                            {k.filename}
                          </label>
                        ))}
                      </fieldset>
                    )}
                    <Button
                      disabled={busy || !preset.name.trim()}
                      onClick={() => void act({ type: "savePreset", preset })}
                    >
                      Save preset
                    </Button>
                    {preset.id && (
                      <Button
                        variant="outline"
                        disabled={busy}
                        onClick={() => {
                          void act({ type: "deletePreset", id: preset.id }).then(() =>
                            setPreset(blankPreset),
                          );
                        }}
                      >
                        Delete preset
                      </Button>
                    )}
                  </section>
                  <section className="space-y-2 border-t pt-3">
                    <h3 className="font-medium">Memories</h3>
                    <p className="text-xs text-muted-foreground">
                      Only approved memories enter runs. Editing text or category requires approval
                      again.
                    </p>
                    <label className="grid gap-1">
                      Filter memory category
                      <select
                        value={memoryCategory}
                        onChange={(e) => setMemoryCategory(e.target.value)}
                      >
                        <option value="all">All categories</option>
                        {[...memoryCategories, "shared-preference", "legacy"].map((kind) => (
                          <option key={kind} value={kind}>
                            {kind}
                          </option>
                        ))}
                      </select>
                    </label>
                    <label className="grid gap-1">
                      New memory
                      <Textarea
                        value={memory}
                        maxLength={2000}
                        onChange={(e) => setMemory(e.target.value)}
                      />
                    </label>
                    <label className="grid gap-1">
                      Memory scope
                      <select value={scope} onChange={(e) => setScope(e.target.value)}>
                        <option value="chat">This chat</option>
                        {project && <option value="project">This project</option>}
                        <option value="global">This profile’s saved chats</option>
                      </select>
                    </label>
                    <Button
                      disabled={busy || !memory.trim()}
                      onClick={() => {
                        void act({
                          type: "proposeMemory",
                          scope,
                          body: memory,
                          sourceMessageId: null,
                        }).then((next) => {
                          if (next) setMemory("");
                        });
                      }}
                    >
                      Propose memory
                    </Button>
                    {(data.unassignedMemories?.length ?? 0) > 0 && (
                      <section
                        className="space-y-2 rounded border p-2"
                        aria-label="Unassigned legacy memories"
                      >
                        <h4 className="font-medium">Unassigned legacy memories</h4>
                        <p className="text-xs text-muted-foreground">
                          These records are excluded from automatic recall. Assign a scope, then
                          review the resulting revision before approving it.
                        </p>
                        {data.unassignedMemories.map((memory) => (
                          <div className="space-y-1 border-t pt-2" key={memory.id}>
                            <p className="whitespace-pre-wrap">{memory.body}</p>
                            <p className="text-xs text-muted-foreground">
                              Revision {memory.revision} · source chat{" "}
                              {memory.sourceConversationId ?? "unknown"}
                            </p>
                            <div className="flex gap-2">
                              <Button
                                variant="outline"
                                size="sm"
                                disabled={busy}
                                onClick={() =>
                                  void act({
                                    type: "assignMemory",
                                    id: memory.id,
                                    expectedRevision: memory.revision,
                                    shared: false,
                                  })
                                }
                              >
                                Assign to {data.profile?.name ?? "this profile"}
                              </Button>
                              <Button
                                variant="outline"
                                size="sm"
                                disabled={busy}
                                onClick={() =>
                                  void act({
                                    type: "assignMemory",
                                    id: memory.id,
                                    expectedRevision: memory.revision,
                                    shared: true,
                                  })
                                }
                              >
                                Assign as shared preference
                              </Button>
                            </div>
                          </div>
                        ))}
                      </section>
                    )}
                    {data.memories
                      .filter(
                        (m) =>
                          m.status !== "deleted" &&
                          (memoryCategory === "all" || m.kind === memoryCategory),
                      )
                      .map((m) => (
                        <div
                          className="space-y-1 rounded border p-2"
                          key={m.id}
                          role="group"
                          aria-label={`Memory ${m.id}`}
                        >
                          <p className="text-xs">
                            {m.profileId ??
                              (m.kind === "shared-preference" ? "Shared" : "Unassigned")}{" "}
                            · {m.kind ?? "fact"} · {m.scope} · {m.status} · revision {m.revision}
                            {data.usedMemories.some(
                              (used) => used.id === m.id && used.revision === m.revision,
                            )
                              ? " · used in latest run"
                              : data.usedMemoryIds.includes(m.id)
                                ? " · earlier revision used in latest run"
                                : ""}
                          </p>
                          {m.profileId && m.kind !== "shared-preference" && (
                            <label className="grid gap-1">
                              Memory category
                              <select
                                value={m.kind ?? "fact"}
                                disabled={busy || !!edits[m.id]}
                                onChange={(e) =>
                                  void act({
                                    type: "setMemoryKind",
                                    id: m.id,
                                    kind: e.target.value as MemoryKind,
                                    expectedRevision: m.revision,
                                  })
                                }
                              >
                                {!memoryCategories.some((kind) => kind === m.kind) && (
                                  <option value={m.kind} disabled>
                                    {m.kind} — choose a category
                                  </option>
                                )}
                                {memoryCategories.map((kind) => (
                                  <option key={kind} value={kind}>
                                    {kind}
                                  </option>
                                ))}
                              </select>
                            </label>
                          )}
                          <label className="grid gap-1">
                            Memory text
                            <Textarea
                              value={edits[m.id]?.body ?? m.body}
                              onChange={(e) =>
                                setEdits({
                                  ...edits,
                                  [m.id]: {
                                    body: e.target.value,
                                    revision: edits[m.id]?.revision ?? m.revision,
                                  },
                                })
                              }
                            />
                          </label>
                          <p className="text-xs text-muted-foreground">
                            Source chat {m.sourceConversationId ?? "removed"}
                            {m.sourceMessageId
                              ? ` · message ${m.sourceMessageId}`
                              : " · user proposal"}
                          </p>
                          {(m.sourceIds?.length ?? 0) > 0 && (
                            <p className="break-all text-xs text-muted-foreground">
                              Source references: {m.sourceIds.join(", ")}
                            </p>
                          )}
                          {edits[m.id] && (
                            <div className="text-xs text-muted-foreground">
                              Save edits before approving. If this memory changed elsewhere, discard
                              edits to review its current text.
                              <Button
                                variant="ghost"
                                size="sm"
                                disabled={busy}
                                onClick={() =>
                                  setEdits((previous) => {
                                    const { [m.id]: _discarded, ...rest } = previous;
                                    return rest;
                                  })
                                }
                              >
                                Discard edits
                              </Button>
                            </div>
                          )}
                          <div className="flex flex-wrap gap-1">
                            <Button
                              variant="outline"
                              size="sm"
                              disabled={busy || !!edits[m.id]}
                              onClick={() =>
                                void act({
                                  type: "assignMemory",
                                  id: m.id,
                                  expectedRevision: m.revision,
                                  shared: m.kind !== "shared-preference",
                                })
                              }
                            >
                              {m.kind === "shared-preference"
                                ? `Move to ${data.profile?.name ?? "this profile"}`
                                : "Move to shared preferences"}
                            </Button>
                            {["approved", "rejected", "edited", "deleted"].map((status) => (
                              <Button
                                variant="outline"
                                size="sm"
                                key={status}
                                disabled={
                                  busy ||
                                  (status === "approved" &&
                                    ((edits[m.id]?.body ?? m.body) !== m.body ||
                                      (edits[m.id]?.revision ?? m.revision) !== m.revision))
                                }
                                onClick={() => {
                                  const submitted = edits[m.id];
                                  void act({
                                    type: "reviewMemory",
                                    id: m.id,
                                    status,
                                    expectedRevision: submitted?.revision ?? m.revision,
                                    body: status === "edited" ? (submitted?.body ?? m.body) : null,
                                  }).then((next) => {
                                    if (next)
                                      setEdits((previous) => {
                                        if (previous[m.id] !== submitted) {
                                          const pending = previous[m.id];
                                          const saved = next.memories.find(
                                            (memory) => memory.id === m.id,
                                          );
                                          if (
                                            status === "edited" &&
                                            submitted &&
                                            pending?.revision === submitted.revision &&
                                            saved?.revision === submitted.revision + 1 &&
                                            saved.body === submitted.body
                                          ) {
                                            return {
                                              ...previous,
                                              [m.id]: { ...pending, revision: saved.revision },
                                            };
                                          }
                                          return previous;
                                        }
                                        const { [m.id]: _reviewed, ...rest } = previous;
                                        return rest;
                                      });
                                  });
                                }}
                              >
                                {
                                  {
                                    approved: "Approve",
                                    rejected: "Reject",
                                    edited: "Save edit",
                                    deleted: "Delete",
                                  }[status]
                                }
                              </Button>
                            ))}
                          </div>
                        </div>
                      ))}
                  </section>
                </>
              )}
              {data.usedMemoryIds.length > 0 && (
                <div className="text-xs">
                  Memories included in the latest run context:
                  {data.usedMemories.map((memory) => (
                    <p key={memory.id}>
                      {memory.id} · revision {memory.revision} · {memory.scope} · source{" "}
                      {memory.sourceMessageId ?? memory.sourceConversationId ?? "user proposal"}
                    </p>
                  ))}
                </div>
              )}
              {data.citations.map((c) => (
                <details key={c.id}>
                  <summary>{c.title}</summary>
                  <p className="whitespace-pre-wrap">{c.excerpt}</p>
                  <p className="text-xs">{c.id}</p>
                </details>
              ))}
              {data.summaries.map((s) => (
                <details key={s.headId}>
                  <summary>
                    Earlier branch context: {s.messageIds.length} messages summarized
                  </summary>
                  <p className="whitespace-pre-wrap">{s.body}</p>
                  <p className="break-all text-xs">
                    Original message IDs: {s.messageIds.join(", ")}
                  </p>
                </details>
              ))}
            </>
          )}
          {error && (
            <p role="alert" className="text-destructive">
              {error}
            </p>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
