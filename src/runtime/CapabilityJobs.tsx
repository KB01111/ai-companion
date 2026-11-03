import { useState } from "react";
import { Button } from "@/components/ui/button";
import { api, errorMessage } from "@/lib/tauri";
import { useCapabilityJobs } from "./capability-jobs";
import { ContentData } from "@/components/chat/ContentData";

export function CapabilityJobs() {
  const { jobs, error } = useCapabilityJobs();
  const [failure, setFailure] = useState<string>();
  const active = jobs.filter(
    (j) => j.status === "running" || (j.error?.startsWith("Result not saved") ?? false),
  );
  if (!active.length && !failure && !error) return null;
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
      {(failure || error) && <p role="alert">{failure || error}</p>}
    </aside>
  );
}
