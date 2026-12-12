import { useAui, useAuiState } from "@assistant-ui/react";
import { useEffect, useState } from "react";
import { MicrophoneIcon } from "@phosphor-icons/react/dist/csr/Microphone";
import { ImageIcon } from "@phosphor-icons/react/dist/csr/Image";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from "@/components/ui/dialog";
import { api, errorMessage } from "@/lib/tauri";
import {
  events,
  type VoiceSnapshot,
  type VoiceMode,
  type ArtifactVersion,
  type AssetRef,
  type AgentEvent,
  type CapabilityJob,
} from "@/bindings";
import { copilotBridge } from "@/copilot/bridge";
import { nativeEventWindow } from "@/features/window-controls/window-role";
import { resolveThreadOwner } from "@/runtime/thread-owner";
import { closedTemporaryChats } from "@/runtime/temporary-lifecycle";
import { ContentData } from "@/components/chat/ContentData";
import { AnalysisControls } from "@/features/analysis/AnalysisControls";
import { ComposerTool } from "@/components/chat/ComposerMoreMenu";

export function MediaControls() {
  const threadKey = useAuiState((s) => s.threadListItem.id);
  const selected = useAuiState((s) => s.threadListItem.remoteId);
  return <MediaEditor key={threadKey} selected={selected} />;
}
function MediaEditor({ selected }: { selected: string | undefined }) {
  const aui = useAui();
  const [open, setOpen] = useState<"voice" | "image">();
  const [sessions, setSessions] = useState<VoiceSnapshot[]>([]);
  const [enabled, setEnabled] = useState<boolean>();
  const [devices, setDevices] = useState<string[]>([]);
  const [device, setDevice] = useState("");
  const [save, setSave] = useState(false);
  const [hide, setHide] = useState(true);
  const [prompt, setPrompt] = useState("");
  const [size, setSize] = useState("1024x1024");
  const [quality, setQuality] = useState("auto");
  const [refs, setRefs] = useState<AssetRef[]>([]);
  const [previous, setPrevious] = useState<string | null>(null);
  const [gallery, setGallery] = useState<ArtifactVersion[]>([]);
  const [galleryCursor, setGalleryCursor] = useState<string | null>(null);
  const [dictations, setDictations] = useState<CapabilityJob[]>([]);
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let alive = true;
    let off: (() => void) | undefined;
    const observed = new Map<string, VoiceSnapshot>();
    const visible = (s: VoiceSnapshot) => !closedTemporaryChats.get().has(s.conversationId);
    const accept = (s: VoiceSnapshot) => {
      if (!alive || !visible(s)) return;
      const old = observed.get(s.id);
      if (old && old.revision >= s.revision) return;
      observed.set(s.id, s);
      setSessions(Array.from(observed.values()));
    };
    const forget = closedTemporaryChats.subscribe(() => {
      for (const [id, s] of observed) if (!visible(s)) observed.delete(id);
      setSessions(Array.from(observed.values()));
      setGallery((g) => g.filter((a) => !closedTemporaryChats.get().has(a.asset.conversationId)));
      setDictations((g) =>
        g.filter((j) => !j.conversationId || !closedTemporaryChats.get().has(j.conversationId)),
      );
      setRefs((g) => g.filter((a) => !closedTemporaryChats.get().has(a.conversationId)));
      if (selected && closedTemporaryChats.get().has(selected)) {
        setPrompt("");
        setOpen(undefined);
        setError(undefined);
      }
    });
    void events
      .voiceChanged(nativeEventWindow())
      .listen(({ payload }) => accept(payload.session))
      .then(async (unlisten) => {
        if (!alive) {
          unlisten();
          return;
        }
        off = unlisten;
        for (const s of await api.listVoiceSessions()) accept(s);
      })
      .catch((e) => {
        if (alive) setError(errorMessage(e));
      });
    return () => {
      alive = false;
      off?.();
      forget();
    };
  }, [selected]);
  const owner = () => resolveThreadOwner(aui);
  function action(work: () => Promise<unknown>) {
    setError(undefined);
    setBusy(true);
    void work()
      .catch((e) => setError(errorMessage(e)))
      .finally(() => setBusy(false));
  }
  function show(which: "voice" | "image") {
    setOpen(which);
    setError(undefined);
    setPrompt(aui.composer().getState().text);
    setRefs([]);
    setPrevious(null);
    setGallery([]);
    setGalleryCursor(null);
    void api
      .getCapabilityProfile()
      .then((p) => setEnabled(p.openaiKeySet))
      .catch((e) => setError(errorMessage(e)));
    if (which === "image")
      action(async () => {
        const id = await owner();
        const result = await api.artifactPage(id, null, true);
        if (
          aui.threadListItem().getState().remoteId === id &&
          !closedTemporaryChats.get().has(id)
        ) {
          setGallery(result.items);
          setGalleryCursor(result.nextCursor);
        }
      });
    if (which === "voice")
      void api
        .listCapabilityJobs()
        .then((j) =>
          setDictations(
            j.filter(
              (j) =>
                j.conversationId === selected &&
                !closedTemporaryChats.get().has(j.conversationId) &&
                j.result?.type === "dictation",
            ),
          ),
        )
        .catch((e) => setError(errorMessage(e)));
  }
  async function start(mode: VoiceMode) {
    const extras = copilotBridge.runExtras();
    const id = await owner();
    const tools = new Map<string, AbortController>();
    const onEvent = (event: AgentEvent) => {
      if (closedTemporaryChats.get().has(id)) {
        for (const t of tools.values()) t.abort();
        tools.clear();
        return;
      }
      if (event.payload.type === "tool.frontend_call") {
        const { toolCallId, toolName, args } = event.payload;
        let turn = tools.get(event.runId);
        if (!turn) {
          turn = new AbortController();
          tools.set(event.runId, turn);
        }
        void copilotBridge
          .runFrontendTool(toolCallId, toolName, args, turn.signal, id)
          .then((result) => api.submitFrontendToolResult(event.runId, toolCallId, result))
          .catch(() => undefined);
      }
      if (
        ["run.completed", "run.cancelled", "run.failed", "run.unsaved"].includes(event.payload.type)
      ) {
        tools.get(event.runId)?.abort();
        tools.delete(event.runId);
      }
    };
    await api.startVoice(
      id,
      {
        mode,
        device: device || null,
        saveRecording: save,
        stopOnHide: hide,
        messageId: null,
        frontendTools: extras.tools as never,
        context: extras.context,
      },
      onEvent,
    );
  }
  const session = sessions.find(
    (s) => s.conversationId === selected && !["stopped", "completed"].includes(s.phase),
  );
  const otherSession = sessions.find(
    (s) => s.conversationId !== selected && !["stopped", "completed"].includes(s.phase),
  );
  const transcript = sessions.findLast(
    (s) => s.conversationId === selected && s.mode === "dictation" && s.transcript,
  )?.transcript;
  const control = (value: Parameters<typeof api.voiceControl>[1]) => {
    if (session) void api.voiceControl(session.id, value).catch((e) => setError(errorMessage(e)));
  };
  return (
    <>
      <AnalysisControls />
      {/* A live voice session stays visible in the composer; otherwise voice is a "+" item. */}
      {session || otherSession ? (
        <Button
          type="button"
          variant="ghost"
          size="sm"
          className="composer-chip h-7 rounded-full px-2.5 text-xs text-muted-foreground"
          aria-label="Voice and dictation"
          onClick={() => show("voice")}
        >
          <MicrophoneIcon className="size-4" />
          <span>
            {(session || otherSession)?.phase}
            {otherSession && !session ? " in another chat" : ""}
          </span>
        </Button>
      ) : (
        <ComposerTool
          label="Voice and dictation"
          menuLabel="Voice conversation"
          icon={<MicrophoneIcon className="size-4" />}
          onClick={() => show("voice")}
        />
      )}
      <ComposerTool
        label="Images"
        menuLabel="Image studio"
        icon={<ImageIcon className="size-4" />}
        onClick={() => show("image")}
      />
      <Dialog
        open={!!open}
        onOpenChange={(v) => {
          if (!v) setOpen(undefined);
        }}
      >
        <DialogContent className="max-h-[85vh] overflow-auto sm:max-w-xl">
          <DialogHeader>
            <DialogTitle>{open === "voice" ? "Voice and dictation" : "Image studio"}</DialogTitle>
            <DialogDescription>
              {open === "voice"
                ? "Microphone audio is sent to the configured OpenAI service. Your selected chat agent handles reasoning and tools. Spoken output is AI generated. Raw microphone recordings are discarded unless you explicitly save them."
                : "Send your prompt and selected references to OpenAI. Generated images are saved as immutable versions in this chat. Progress and cancellation appear below the composer."}
            </DialogDescription>
          </DialogHeader>
          {enabled === false && (
            <p role="status">
              Set up OpenAI in Settings → Providers → Capability services to enable this feature.
            </p>
          )}
          {open === "voice" ? (
            <>
              {otherSession && !session && (
                <div role="status">
                  A voice session is active in another chat.{" "}
                  <Button
                    variant="outline"
                    onClick={() =>
                      void api
                        .voiceControl(otherSession.id, "stop")
                        .catch((e) => setError(errorMessage(e)))
                    }
                  >
                    Stop other voice session
                  </Button>
                </div>
              )}
              {session ? (
                <>
                  <p role="status">
                    {session.mode}: {session.phase} · {session.ownerWindow}
                  </p>
                  <div className="flex flex-wrap gap-2">
                    <Button
                      disabled={session.phase !== "recording"}
                      onClick={() => control("finish")}
                    >
                      Finish utterance
                    </Button>
                    <Button
                      variant="outline"
                      onClick={() => control(session.muted ? "unmute" : "mute")}
                    >
                      {session.muted ? "Unmute microphone" : "Mute microphone"}
                    </Button>
                    <Button variant="outline" onClick={() => control("interrupt")}>
                      Interrupt voice
                    </Button>
                    <Button variant="destructive" onClick={() => control("stop")}>
                      Stop voice
                    </Button>
                  </div>
                </>
              ) : (
                <>
                  <label className="space-y-1 text-sm">
                    Microphone
                    <select
                      aria-label="Microphone"
                      value={device}
                      onChange={(e) => setDevice(e.target.value)}
                      className="w-full rounded border bg-background p-2"
                    >
                      <option value="">System default</option>
                      {devices.map((d, i) => (
                        <option key={`${d}-${i}`} value={d}>
                          {d}
                        </option>
                      ))}
                    </select>
                  </label>
                  <Button
                    variant="ghost"
                    onClick={() => action(async () => setDevices(await api.listAudioDevices()))}
                  >
                    Refresh microphones
                  </Button>
                  <label className="flex gap-2 text-sm">
                    <input
                      type="checkbox"
                      checked={save}
                      onChange={(e) => setSave(e.target.checked)}
                    />
                    Save raw microphone recordings
                  </label>
                  <label className="flex gap-2 text-sm">
                    <input
                      type="checkbox"
                      checked={hide}
                      onChange={(e) => setHide(e.target.checked)}
                    />
                    Stop voice when its window is hidden or closed
                  </label>
                  <div className="flex flex-wrap gap-2">
                    <Button
                      disabled={busy || enabled === false}
                      onClick={() => action(() => start("dictation"))}
                    >
                      Start dictation
                    </Button>
                    <Button
                      disabled={busy || enabled === false}
                      onClick={() => action(() => start("conversation"))}
                    >
                      Start voice conversation
                    </Button>
                    <Button
                      variant="outline"
                      disabled={busy || enabled === false}
                      onClick={() => action(() => start("readAloud"))}
                    >
                      Read latest answer aloud
                    </Button>
                  </div>
                  <p className="text-xs text-muted-foreground">
                    Finish each utterance to send it. Interrupt stops the current turn and returns
                    to recording. Stop discards unfinished audio. A session can be controlled from
                    either window.
                  </p>
                </>
              )}
              {transcript && (
                <>
                  <p className="whitespace-pre-wrap">{transcript}</p>
                  <Button onClick={() => aui.composer().setText(transcript)}>
                    Use dictation in composer
                  </Button>
                </>
              )}
              {dictations.map(
                (j) =>
                  j.result?.type === "dictation" && (
                    <details key={j.id}>
                      <summary>Saved dictation</summary>
                      <p>{j.result.text}</p>
                      <Button
                        onClick={() => {
                          if (j.result?.type === "dictation") aui.composer().setText(j.result.text);
                        }}
                      >
                        Use saved dictation
                      </Button>
                      {j.result.recording && (
                        <ContentData
                          data={{ type: "audio", asset: j.result.recording, transcript: null }}
                        />
                      )}
                    </details>
                  ),
              )}
            </>
          ) : (
            <>
              <label className="text-sm">
                Image prompt
                <textarea
                  aria-label="Image prompt"
                  className="mt-1 w-full rounded border bg-background p-2"
                  value={prompt}
                  maxLength={16000}
                  onChange={(e) => setPrompt(e.target.value)}
                />
              </label>
              <div className="flex gap-3">
                <label>
                  Size
                  <select
                    aria-label="Image size"
                    className="block rounded border bg-background p-2"
                    value={size}
                    onChange={(e) => setSize(e.target.value)}
                  >
                    {["auto", "1024x1024", "1536x1024", "1024x1536"].map((s) => (
                      <option key={s}>{s}</option>
                    ))}
                  </select>
                </label>
                <label>
                  Quality
                  <select
                    aria-label="Image quality"
                    className="block rounded border bg-background p-2"
                    value={quality}
                    onChange={(e) => setQuality(e.target.value)}
                  >
                    {["auto", "low", "medium", "high", "xhigh", "max"].map((s) => (
                      <option key={s}>{s}</option>
                    ))}
                  </select>
                </label>
              </div>
              <Button
                variant="outline"
                disabled={busy || refs.length >= 4}
                onClick={() =>
                  action(async () => {
                    const id = await owner();
                    const asset = await api.pickAsset(id);
                    if (
                      asset &&
                      aui.threadListItem().getState().remoteId === id &&
                      !closedTemporaryChats.get().has(id)
                    ) {
                      if (!asset.mime.startsWith("image/"))
                        throw new Error("Choose a PNG, JPEG or WebP reference image.");
                      setRefs((r) => [...r, asset]);
                    }
                  })
                }
              >
                Add reference image
              </Button>
              {refs.map((a, i) => (
                <div
                  key={`${a.id}-${i}`}
                  className="flex items-center justify-between gap-2 text-sm"
                >
                  <span>{a.filename}</span>
                  <Button
                    variant="ghost"
                    onClick={() => setRefs((r) => r.filter((_, n) => n !== i))}
                  >
                    Remove reference {i + 1}
                  </Button>
                </div>
              ))}
              <Button
                disabled={busy || !prompt.trim() || enabled === false}
                onClick={() =>
                  action(async () => {
                    await api.imageAction(await owner(), {
                      prompt,
                      size,
                      quality,
                      referenceIds: refs.map((r) => r.id),
                      previousArtifactId: previous,
                    });
                    setOpen(undefined);
                  })
                }
              >
                {refs.length ? "Edit image" : "Generate image"}
              </Button>
              <Button
                variant="ghost"
                onClick={() =>
                  action(async () => {
                    const id = await owner();
                    const result = await api.artifactPage(id, null, true);
                    if (
                      !closedTemporaryChats.get().has(id) &&
                      aui.threadListItem().getState().remoteId === id
                    ) {
                      setGallery(result.items);
                      setGalleryCursor(result.nextCursor);
                    }
                  })
                }
              >
                Refresh image gallery
              </Button>
              {gallery.map((a) => (
                <section key={`${a.id}-${a.version}`}>
                  <ContentData data={{ type: "artifact", artifact: a }} />
                  <Button
                    variant="outline"
                    onClick={() => {
                      setRefs([a.asset]);
                      setPrevious(a.id);
                      setPrompt("");
                    }}
                  >
                    Edit version {a.version}
                  </Button>
                </section>
              ))}
              {galleryCursor && (
                <Button
                  variant="outline"
                  disabled={busy}
                  onClick={() =>
                    action(async () => {
                      const id = await owner();
                      const result = await api.artifactPage(id, galleryCursor, true);
                      if (
                        !closedTemporaryChats.get().has(id) &&
                        aui.threadListItem().getState().remoteId === id
                      ) {
                        setGallery((old) => [...old, ...result.items]);
                        setGalleryCursor(result.nextCursor);
                      }
                    })
                  }
                >
                  Load more images
                </Button>
              )}
            </>
          )}
          {error && (
            <p role="alert" className="text-sm text-destructive">
              {error}
            </p>
          )}
        </DialogContent>
      </Dialog>
    </>
  );
}
