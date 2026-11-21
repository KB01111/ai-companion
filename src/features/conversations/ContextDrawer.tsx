import { useEffect, useState } from "react";
import { useAui, useAuiState } from "@assistant-ui/react";
import type {
  ChatConfig,
  ContextAction,
  ContextState,
  Memory,
  MemoryKind,
  Preset,
  Project,
} from "@/bindings";
import { api, errorMessage } from "@/lib/tauri";
import { SlidersHorizontalIcon } from "@phosphor-icons/react/dist/csr/SlidersHorizontal";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { putConversation } from "./conversation-store";
import { PROVIDER_ORDER } from "@/features/settings/providers-store";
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

const selectClassName =
  "h-9 w-full rounded-lg border border-white/[0.08] bg-[#080C14]/80 px-3 text-xs text-foreground transition-colors focus:border-primary/60 focus:outline-none disabled:cursor-not-allowed disabled:opacity-50";

/** Slide-over Context & Memory Drawer docked to the right edge of the viewport. */
export function ContextDrawer() {
  const selected = useAuiState((s) => s.threadListItem.remoteId);
  return <ContextEditor key={selected ?? "new"} selected={selected} />;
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

  async function owner() {
    return selected ?? (await aui.threadListItem().initialize()).remoteId;
  }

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
  const activeMemoriesCount = data?.memories.filter((m) => m.status !== "deleted").length ?? 0;

  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          className={cn(
            "h-7 gap-1.5 rounded-full text-xs font-normal text-muted-foreground transition-colors hover:bg-white/[0.06] hover:text-foreground active:scale-[0.98]",
            temporary ? "px-2.5" : "w-7 p-0",
          )}
          aria-label="Chat context"
          title="Chat context"
        >
          <SlidersHorizontalIcon className="size-4" />
          {temporary && <span>Temporary</span>}
        </Button>
      </DialogTrigger>
      <DialogContent
        aria-describedby={undefined}
        className="inset-y-0 right-0 left-auto top-0 flex h-full max-h-screen w-full max-w-xl translate-x-0 translate-y-0 flex-col gap-0 overflow-hidden rounded-none border-y-0 border-r-0 border-l border-white/[0.08] bg-[#0F1623]/95 p-0 backdrop-blur-xl shadow-pop duration-300 ease-(--ease-out) data-[state=closed]:slide-out-to-right data-[state=closed]:zoom-out-100! data-[state=open]:slide-in-from-right data-[state=open]:zoom-in-100! sm:max-w-xl"
      >
        <DialogHeader className="shrink-0 border-b border-white/[0.08] bg-[#080C14]/70 px-5 py-4 text-left">
          <div className="flex items-center justify-between gap-3 pr-7">
            <DialogTitle className="text-sm font-semibold tracking-tight text-foreground">
              Chat context
            </DialogTitle>
            {data && (
              <div className="flex flex-wrap items-center gap-1.5 font-mono text-[11px] text-muted-foreground">
                <span className="rounded-md border border-white/[0.08] bg-[#162033]/70 px-2 py-0.5 text-foreground/90">
                  {data.temporary ? "Temp session" : "Active context"}
                </span>
                {!data.temporary && (
                  <span className="rounded-md border border-white/[0.08] bg-[#162033]/50 px-2 py-0.5">
                    {activeMemoriesCount} mem
                  </span>
                )}
              </div>
            )}
          </div>
        </DialogHeader>

        <div className="min-h-0 flex-1 space-y-4 overflow-y-auto px-5 py-4 text-sm">
          {/* Section 1: System Telemetry & Model Capacity */}
          <div className="space-y-3 rounded-xl border border-white/[0.08] bg-[#162033]/40 p-4">
            <div className="flex items-center justify-between gap-2">
              <span className="font-mono text-[11px] font-medium tracking-wider text-muted-foreground uppercase">
                System Telemetry &amp; Session
              </span>
              {data?.temporary && (
                <span className="rounded-full border border-amber-400/30 bg-amber-500/10 px-2 py-0.5 font-mono text-[10px] text-amber-300">
                  Ephemeral
                </span>
              )}
            </div>

            <div className="flex flex-wrap gap-2">
              <Button
                size="sm"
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
                  size="sm"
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
              {!selected && (
                <Button
                  size="sm"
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
            </div>

            {data?.temporary && (
              <p className="rounded-lg border border-white/[0.08] bg-[#080C14]/60 p-2.5 text-xs text-muted-foreground">
                Temporary chat: transcripts, attachments and results are discarded on close.
                Memories and project knowledge are disabled.
              </p>
            )}

            {data && (
              <>
                <p className="rounded-lg border border-white/[0.08] bg-[#080C14]/60 p-2.5 text-xs leading-relaxed text-muted-foreground">
                  Model capacity: {data.metadata.contextWindow ?? 4096} tokens ·{" "}
                  {data.metadata.source}. Vision:{" "}
                  {data.metadata.vision ? "supported" : "use configured vision service"}.
                  Permissions always come from backend approvals and the selected workspace.
                </p>

                {data.metadata.reasoningLevels.length > 0 && (
                  <label className="grid gap-1.5 text-xs font-medium text-foreground/90">
                    Reasoning effort
                    <select
                      className={selectClassName}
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
              </>
            )}
          </div>

          {data && (
            <>
              {/* Section 2: Persona, Profile & Assistant Presets */}
              <div className="space-y-4 rounded-xl border border-white/[0.08] bg-[#162033]/40 p-4">
                <span className="block font-mono text-[11px] font-medium tracking-wider text-muted-foreground uppercase">
                  Persona, Profile &amp; Presets
                </span>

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

                <div className="space-y-2.5">
                  <label className="grid gap-1.5 text-xs font-medium text-foreground/90">
                    Chat instructions
                    <Textarea
                      value={data.config.instructions}
                      maxLength={16000}
                      onChange={(e) =>
                        setData({
                          ...data,
                          config: { ...data.config, instructions: e.target.value },
                        })
                      }
                    />
                  </label>
                  <Button
                    size="sm"
                    disabled={busy}
                    onClick={() => void configure({ instructions: data.config.instructions })}
                  >
                    Save chat instructions
                  </Button>
                </div>

                {!data.temporary && (
                  <PresetsSection
                    data={data}
                    preset={preset}
                    setPreset={setPreset}
                    tools={tools}
                    busy={busy}
                    configure={configure}
                    act={act}
                  />
                )}
              </div>

              {/* Section 3: Projects & Knowledge Files */}
              {!data.temporary && (
                <ProjectsSection
                  data={data}
                  project={project}
                  name={name}
                  setName={setName}
                  instructions={instructions}
                  setInstructions={setInstructions}
                  busy={busy}
                  setBusy={setBusy}
                  setError={setError}
                  owner={owner}
                  configure={configure}
                  act={act}
                />
              )}

              {/* Section 4: Active Memories & Transfers */}
              {!data.temporary && (
                <div className="space-y-4 rounded-xl border border-white/[0.08] bg-[#162033]/40 p-4">
                  <span className="block font-mono text-[11px] font-medium tracking-wider text-muted-foreground uppercase">
                    Active Memories &amp; Transfers
                  </span>

                  {data.profile && (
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

                  <MemoriesSection
                    data={data}
                    project={project}
                    memory={memory}
                    setMemory={setMemory}
                    scope={scope}
                    setScope={setScope}
                    memoryCategory={memoryCategory}
                    setMemoryCategory={setMemoryCategory}
                    edits={edits}
                    setEdits={setEdits}
                    busy={busy}
                    act={act}
                  />
                </div>
              )}

              {data.usedMemoryIds.length > 0 && (
                <div className="space-y-1 rounded-xl border border-white/[0.08] bg-[#162033]/30 p-3.5 text-xs">
                  <p className="font-medium text-foreground/90">
                    Memories included in the latest run context:
                  </p>
                  {data.usedMemories.map((usedMemory) => (
                    <p key={usedMemory.id} className="font-mono text-[11px] text-muted-foreground">
                      {usedMemory.id} · revision {usedMemory.revision} · {usedMemory.scope} · source{" "}
                      {usedMemory.sourceMessageId ??
                        usedMemory.sourceConversationId ??
                        "user proposal"}
                    </p>
                  ))}
                </div>
              )}

              {data.citations.map((c) => (
                <details
                  key={c.id}
                  className="rounded-xl border border-white/[0.08] bg-[#162033]/30 p-3 text-xs"
                >
                  <summary className="cursor-pointer font-medium text-foreground">
                    {c.title}
                  </summary>
                  <p className="mt-2 whitespace-pre-wrap text-muted-foreground">{c.excerpt}</p>
                  <p className="mt-1 font-mono text-[11px] text-muted-foreground/70">{c.id}</p>
                </details>
              ))}

              {data.summaries.map((s) => (
                <details
                  key={s.headId}
                  className="rounded-xl border border-white/[0.08] bg-[#162033]/30 p-3 text-xs"
                >
                  <summary className="cursor-pointer font-medium text-foreground">
                    Earlier branch context: {s.messageIds.length} messages summarized
                  </summary>
                  <p className="mt-2 whitespace-pre-wrap text-muted-foreground">{s.body}</p>
                  <p className="mt-1 break-all font-mono text-[11px] text-muted-foreground/70">
                    Original message IDs: {s.messageIds.join(", ")}
                  </p>
                </details>
              ))}
            </>
          )}

          {error && (
            <p
              role="alert"
              className="rounded-lg border border-destructive/30 bg-destructive/10 px-3 py-2 text-xs text-destructive"
            >
              {error}
            </p>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}

function ProjectsSection({
  data,
  project,
  name,
  setName,
  instructions,
  setInstructions,
  busy,
  setBusy,
  setError,
  owner,
  configure,
  act,
}: {
  data: ContextState;
  project: Project | undefined;
  name: string;
  setName: (value: string) => void;
  instructions: string;
  setInstructions: (value: string) => void;
  busy: boolean;
  setBusy: (value: boolean) => void;
  setError: (value: string | undefined) => void;
  owner: () => Promise<string>;
  configure: (patch: Partial<ChatConfig>) => Promise<void>;
  act: (action: ContextAction, propagate?: boolean) => Promise<ContextState | undefined>;
}) {
  return (
    <section className="space-y-3 rounded-xl border border-white/[0.08] bg-[#162033]/40 p-4">
      <div className="flex items-center justify-between gap-2">
        <h3 className="font-medium text-foreground">Projects</h3>
        <span className="font-mono text-[11px] text-muted-foreground">
          {data.projects.length} saved
        </span>
      </div>
      <label className="grid gap-1.5 text-xs font-medium text-foreground/90">
        Project
        <select
          className={selectClassName}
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
      <label className="grid gap-1.5 text-xs font-medium text-foreground/90">
        Project name
        <Input value={name} maxLength={200} onChange={(e) => setName(e.target.value)} />
      </label>
      <label className="grid gap-1.5 text-xs font-medium text-foreground/90">
        Project instructions
        <Textarea
          value={instructions}
          maxLength={16000}
          onChange={(e) => setInstructions(e.target.value)}
        />
      </label>
      <div className="flex flex-wrap gap-2">
        <Button
          size="sm"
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
              size="sm"
              onClick={() => {
                setName(project.title);
                setInstructions(project.instructions);
              }}
            >
              Load project for editing
            </Button>
            <Button
              size="sm"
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
              size="sm"
              disabled={busy}
              onClick={() => void act({ type: "deleteProject", id: project.id })}
            >
              Delete project
            </Button>
          </>
        )}
      </div>
      {project && (
        <div className="space-y-2.5 border-t border-white/[0.08] pt-3">
          <p className="text-xs text-muted-foreground">
            Knowledge is authorized for chats in {project.title}. It grants no access to files on
            your computer.
          </p>
          <Button
            size="sm"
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
            <div
              className="flex items-center justify-between gap-2 rounded-lg border border-white/[0.08] bg-[#080C14]/60 px-3 py-1.5 text-xs"
              key={k.id}
            >
              <span className="truncate font-mono">{k.filename}</span>
              <Button
                variant="ghost"
                size="sm"
                disabled={busy}
                onClick={() => void act({ type: "removeKnowledge", id: k.id })}
              >
                Remove
              </Button>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}

function PresetsSection({
  data,
  preset,
  setPreset,
  tools,
  busy,
  configure,
  act,
}: {
  data: ContextState;
  preset: Preset;
  setPreset: (preset: Preset) => void;
  tools: string[];
  busy: boolean;
  configure: (patch: Partial<ChatConfig>) => Promise<void>;
  act: (action: ContextAction, propagate?: boolean) => Promise<ContextState | undefined>;
}) {
  return (
    <section className="space-y-3 border-t border-white/[0.08] pt-3">
      <h3 className="font-medium text-foreground">Assistant presets</h3>
      <div className="grid gap-2.5 sm:grid-cols-2">
        <label className="grid gap-1.5 text-xs font-medium text-foreground/90">
          Active preset
          <select
            className={selectClassName}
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
        <label className="grid gap-1.5 text-xs font-medium text-foreground/90">
          Edit preset
          <select
            className={selectClassName}
            value={preset.id}
            onChange={(e) =>
              setPreset(data.presets.find((p) => p.id === e.target.value) ?? blankPreset)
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
      </div>
      <label className="grid gap-1.5 text-xs font-medium text-foreground/90">
        Preset name
        <Input
          value={preset.name}
          maxLength={200}
          onChange={(e) => setPreset({ ...preset, name: e.target.value })}
        />
      </label>
      <label className="grid gap-1.5 text-xs font-medium text-foreground/90">
        Preset instructions
        <Textarea
          value={preset.instructions}
          maxLength={16000}
          onChange={(e) => setPreset({ ...preset, instructions: e.target.value })}
        />
      </label>
      <label className="grid gap-1.5 text-xs font-medium text-foreground/90">
        Preferred provider
        <select
          className={selectClassName}
          value={preset.provider ?? ""}
          onChange={(e) =>
            setPreset({
              ...preset,
              provider: e.target.value || null,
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
        <label className="grid gap-1.5 text-xs font-medium text-foreground/90">
          Preferred model
          <Input
            value={preset.model ?? ""}
            maxLength={200}
            onChange={(e) => setPreset({ ...preset, model: e.target.value })}
          />
        </label>
      )}
      <fieldset className="space-y-1.5 rounded-lg border border-white/[0.08] bg-[#080C14]/50 p-3">
        <legend className="px-1 text-xs font-medium text-muted-foreground">Allowed tools</legend>
        <div className="grid grid-cols-2 gap-1.5">
          {tools.map((tool) => (
            <label className="flex items-center gap-2 font-mono text-xs" key={tool}>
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
              <span className="truncate">{tool}</span>
            </label>
          ))}
        </div>
      </fieldset>
      {data.knowledge.length > 0 && (
        <fieldset className="space-y-1.5 rounded-lg border border-white/[0.08] bg-[#080C14]/50 p-3">
          <legend className="px-1 text-xs font-medium text-muted-foreground">
            Knowledge references (empty uses project retrieval)
          </legend>
          {data.knowledge.map((k) => (
            <label className="flex items-center gap-2 text-xs" key={k.id}>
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
      <div className="flex flex-wrap gap-2">
        <Button
          size="sm"
          disabled={busy || !preset.name.trim()}
          onClick={() => void act({ type: "savePreset", preset })}
        >
          Save preset
        </Button>
        {preset.id && (
          <Button
            variant="outline"
            size="sm"
            disabled={busy}
            onClick={() => {
              void act({ type: "deletePreset", id: preset.id }).then(() => setPreset(blankPreset));
            }}
          >
            Delete preset
          </Button>
        )}
      </div>
    </section>
  );
}

function MemoriesSection({
  data,
  project,
  memory,
  setMemory,
  scope,
  setScope,
  memoryCategory,
  setMemoryCategory,
  edits,
  setEdits,
  busy,
  act,
}: {
  data: ContextState;
  project: Project | undefined;
  memory: string;
  setMemory: (value: string) => void;
  scope: string;
  setScope: (value: string) => void;
  memoryCategory: string;
  setMemoryCategory: (value: string) => void;
  edits: Record<string, { body: string; revision: number }>;
  setEdits: React.Dispatch<
    React.SetStateAction<Record<string, { body: string; revision: number }>>
  >;
  busy: boolean;
  act: (action: ContextAction, propagate?: boolean) => Promise<ContextState | undefined>;
}) {
  return (
    <section className="space-y-3 border-t border-white/[0.08] pt-3">
      <div className="space-y-1">
        <h3 className="font-medium text-foreground">Memories</h3>
        <p className="text-xs text-muted-foreground">
          Only approved memories enter runs. Editing text or category requires approval again.
        </p>
      </div>
      <div className="grid gap-2.5 sm:grid-cols-2">
        <label className="grid gap-1.5 text-xs font-medium text-foreground/90">
          Filter memory category
          <select
            className={selectClassName}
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
        <label className="grid gap-1.5 text-xs font-medium text-foreground/90">
          Memory scope
          <select
            className={selectClassName}
            value={scope}
            onChange={(e) => setScope(e.target.value)}
          >
            <option value="chat">This chat</option>
            {project && <option value="project">This project</option>}
            <option value="global">This profile’s saved chats</option>
          </select>
        </label>
      </div>
      <label className="grid gap-1.5 text-xs font-medium text-foreground/90">
        New memory
        <Textarea value={memory} maxLength={2000} onChange={(e) => setMemory(e.target.value)} />
      </label>
      <Button
        size="sm"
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
          className="space-y-2.5 rounded-lg border border-amber-400/25 bg-[#080C14]/70 p-3"
          aria-label="Unassigned legacy memories"
        >
          <h4 className="text-xs font-medium text-amber-200">Unassigned legacy memories</h4>
          <p className="text-xs text-muted-foreground">
            These records are excluded from automatic recall. Assign a scope, then review the
            resulting revision before approving it.
          </p>
          {data.unassignedMemories.map((unassigned) => (
            <div className="space-y-1.5 border-t border-white/[0.08] pt-2.5" key={unassigned.id}>
              <p className="whitespace-pre-wrap text-xs">{unassigned.body}</p>
              <p className="font-mono text-[11px] text-muted-foreground">
                Revision {unassigned.revision} · source chat{" "}
                {unassigned.sourceConversationId ?? "unknown"}
              </p>
              <div className="flex flex-wrap gap-2">
                <Button
                  variant="outline"
                  size="sm"
                  disabled={busy}
                  onClick={() =>
                    void act({
                      type: "assignMemory",
                      id: unassigned.id,
                      expectedRevision: unassigned.revision,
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
                      id: unassigned.id,
                      expectedRevision: unassigned.revision,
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
          (m) => m.status !== "deleted" && (memoryCategory === "all" || m.kind === memoryCategory),
        )
        .map((m) => (
          <MemoryCard
            key={m.id}
            memory={m}
            data={data}
            edits={edits}
            setEdits={setEdits}
            busy={busy}
            act={act}
          />
        ))}
    </section>
  );
}

function MemoryCard({
  memory: m,
  data,
  edits,
  setEdits,
  busy,
  act,
}: {
  memory: Memory;
  data: ContextState;
  edits: Record<string, { body: string; revision: number }>;
  setEdits: React.Dispatch<
    React.SetStateAction<Record<string, { body: string; revision: number }>>
  >;
  busy: boolean;
  act: (action: ContextAction, propagate?: boolean) => Promise<ContextState | undefined>;
}) {
  return (
    <div
      className="space-y-2.5 rounded-lg border border-white/[0.08] bg-[#080C14]/70 p-3"
      role="group"
      aria-label={`Memory ${m.id}`}
    >
      <p className="font-mono text-[11px] text-muted-foreground">
        {m.profileId ?? (m.kind === "shared-preference" ? "Shared" : "Unassigned")} ·{" "}
        {m.kind ?? "fact"} · {m.scope} · {m.status} · revision {m.revision}
        {data.usedMemories.some((used) => used.id === m.id && used.revision === m.revision)
          ? " · used in latest run"
          : data.usedMemoryIds.includes(m.id)
            ? " · earlier revision used in latest run"
            : ""}
      </p>
      {m.profileId && m.kind !== "shared-preference" && (
        <label className="grid gap-1 text-xs font-medium text-foreground/90">
          Memory category
          <select
            className={selectClassName}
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
      <label className="grid gap-1 text-xs font-medium text-foreground/90">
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
      <p className="font-mono text-[11px] text-muted-foreground">
        Source chat {m.sourceConversationId ?? "removed"}
        {m.sourceMessageId ? ` · message ${m.sourceMessageId}` : " · user proposal"}
      </p>
      {(m.sourceIds?.length ?? 0) > 0 && (
        <p className="break-all font-mono text-[11px] text-muted-foreground">
          Source references: {m.sourceIds.join(", ")}
        </p>
      )}
      {edits[m.id] && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-amber-400/20 bg-amber-500/10 px-2.5 py-1.5 text-xs text-muted-foreground">
          <span>
            Save edits before approving. If this memory changed elsewhere, discard edits to review
            its current text.
          </span>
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
      <div className="flex flex-wrap gap-1.5 pt-0.5">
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
                      const saved = next.memories.find((memory) => memory.id === m.id);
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
  );
}
