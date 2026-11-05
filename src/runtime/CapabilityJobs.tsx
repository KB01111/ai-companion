import { useState } from "react";
import { Button } from "@/components/ui/button";
import { api, errorMessage } from "@/lib/tauri";
import { isUnresolvedCapabilityJob, useCapabilityJobs } from "./capability-jobs";
import { ContentData } from "@/components/chat/ContentData";

export function CapabilityJobs() {
  const { jobs, error } = useCapabilityJobs();
  const [failure, setFailure] = useState<string>();
  const [dismissed, setDismissed] = useState<Set<string>>(() => new Set());
  const active = jobs.filter(isUnresolvedCapabilityJob);
  const failed = jobs
    .filter(
      (j) =>
        !isUnresolvedCapabilityJob(j) &&
        ["failed", "cancelled", "interrupted"].includes(j.status) &&
        !dismissed.has(j.id),
    )
    .slice(0, 5);
  if (!active.length && !failed.length && !failure && !error) return null;
  const run = (action: Promise<unknown>) => {
    void action.catch((e) => setFailure(errorMessage(e)));
  };
  return (
    <aside aria-label="Capability operations" className="border-t border-border p-3 text-sm">
      {active.map((job) => (
        <div key={job.id} className="flex flex-wrap items-center gap-2">
          <span>
            {job.capability}: {job.progress}%
          </span>
          {job.status === "running" ? (
            <Button variant="ghost" size="sm" onClick={() => run(api.cancelCapabilityJob(job.id))}>
              Cancel operation
            </Button>
          ) : (
            <>
              <span role="alert">{job.error}</span>
              {job.result?.type === "content" && (
                <div className="w-full whitespace-pre-wrap">
                  {job.result.parts.map((part, index) =>
                    part.type === "text" ? (
                      <p key={index}>{part.text}</p>
                    ) : (
                      <ContentData key={index} data={part} />
                    ),
                  )}
                </div>
              )}
              {job.result?.type === "importedAsset" && (
                <ContentData data={{ type: "asset", asset: job.result.asset }} />
              )}
              {job.result?.type === "dictation" && (
                <div className="w-full whitespace-pre-wrap">
                  <p>{job.result.text}</p>
                  {job.result.recording && (
                    <ContentData
                      data={{ type: "audio", asset: job.result.recording, transcript: null }}
                    />
                  )}
                </div>
              )}
              {job.result?.type === "voice" && (
                <p className="w-full whitespace-pre-wrap">{job.result.transcript}</p>
              )}
              {job.result?.type === "transcription" && (
                <p className="w-full whitespace-pre-wrap">{job.result.text}</p>
              )}
              <Button size="sm" onClick={() => run(api.resolveCapabilitySave(job.id, false))}>
                Retry save
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={() => run(api.resolveCapabilitySave(job.id, true))}
              >
                Discard result
              </Button>
            </>
          )}
        </div>
      ))}
      {failed.map((job) => (
        <div key={job.id} className="mt-2 flex flex-wrap items-center gap-2">
          <p role="alert">
            {job.capability}:{" "}
            {job.error ??
              (job.status === "interrupted"
                ? "Operation interrupted by restart."
                : "Operation cancelled.")}
          </p>
          <p className="text-xs text-muted-foreground">
            Retry from{" "}
            {job.capability === "web-research"
              ? "Research"
              : job.capability === "scheduled-work"
                ? "Scheduled work in Settings > Commands after inspecting external state"
                : job.capability === "mcp-setup"
                  ? "MCP integrations in Settings > Commands"
                  : job.capability === "vision"
                    ? "Describe attachment"
                    : job.capability === "audio-transcription"
                      ? "Transcribe with OpenAI on the audio attachment"
                      : job.capability === "attachment-import"
                        ? "Attach file"
                        : job.capability === "voice"
                          ? "Voice and dictation"
                          : job.capability === "image"
                            ? "Images"
                            : "the capability service setup"}
            .
          </p>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => setDismissed((previous) => new Set([...previous, job.id]))}
          >
            Dismiss operation
          </Button>
        </div>
      ))}
      {(failure || error) && <p role="alert">{failure || error}</p>}
    </aside>
  );
}
