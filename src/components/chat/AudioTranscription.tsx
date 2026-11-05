import { useEffect, useState } from "react";
import type { AssetRef } from "@/bindings";
import { api, errorMessage } from "@/lib/tauri";
import { Button } from "@/components/ui/button";
import { useCapabilityJobs } from "@/runtime/capability-jobs";
import { closedTemporaryChats } from "@/runtime/temporary-lifecycle";

export function AudioTranscription({ asset }: { asset: AssetRef }) {
  const { jobs } = useCapabilityJobs();
  const [working, setWorking] = useState(false);
  const [context, setContext] = useState<string>();
  const [error, setError] = useState<string>();
  const job = jobs.find(
    (j) =>
      j.conversationId === asset.conversationId &&
      j.result?.type === "transcription" &&
      j.result.assetId === asset.id,
  );
  const running = jobs.some(
    (j) =>
      j.conversationId === asset.conversationId &&
      j.capability === "audio-transcription" &&
      j.status === "running",
  );
  useEffect(
    () =>
      closedTemporaryChats.subscribe(() => {
        if (closedTemporaryChats.get().has(asset.conversationId)) {
          setContext(undefined);
          setError(undefined);
        }
      }),
    [asset.conversationId],
  );
  const closed = closedTemporaryChats.get().has(asset.conversationId);
  const text = closed
    ? undefined
    : (context ?? (job?.result?.type === "transcription" ? job.result.text : undefined));
  const run = (action: () => Promise<unknown>) => {
    if (closedTemporaryChats.get().has(asset.conversationId)) return;
    setWorking(true);
    setError(undefined);
    void action()
      .catch((e) => {
        if (!closedTemporaryChats.get().has(asset.conversationId)) setError(errorMessage(e));
      })
      .finally(() => setWorking(false));
  };
  return (
    <div className="mt-2 max-w-sm space-y-1 text-xs">
      <p className="text-muted-foreground">
        Uploads this audio to the separately configured OpenAI capability service using
        gpt-transcribe. Charges may apply. The saved transcript is used on your next send. WAV/MP3,
        up to 25 MB and 30 minutes.
      </p>
      <Button
        variant="ghost"
        size="sm"
        disabled={working || running || closed}
        onClick={() => run(() => api.transcribeAttachment(asset.conversationId, asset.id))}
      >
        {running ? "Transcribing audio…" : "Transcribe with OpenAI"}
      </Button>
      <Button
        variant="ghost"
        size="sm"
        disabled={working || closed}
        onClick={() =>
          run(async () => {
            const saved = await api.readAssetContext(asset.conversationId, asset.id);
            if (!closedTemporaryChats.get().has(asset.conversationId))
              setContext(
                saved ??
                  "No saved transcript. Choose Transcribe with OpenAI to upload this audio explicitly.",
              );
          })
        }
      >
        Preview saved transcript
      </Button>
      {text && (
        <details open>
          <summary>Audio transcript</summary>
          <p className="max-h-64 overflow-auto whitespace-pre-wrap">{text}</p>
        </details>
      )}
      {error && (
        <p role="alert" className="text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}
