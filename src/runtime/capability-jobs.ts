import { useEffect, useState } from "react";
import { events, type CapabilityJob } from "@/bindings";
import { api, errorMessage } from "@/lib/tauri";

export function isUnresolvedCapabilityJob(job: CapabilityJob): boolean {
  return job.status === "running" || (job.error?.startsWith("Result not saved") ?? false);
}

/** Recovery controls must outlive history churn; only resolved records may be evicted. */
function limitResolvedHistory(jobs: CapabilityJob[]): CapabilityJob[] {
  let resolved = 0;
  return jobs.filter((job) => isUnresolvedCapabilityJob(job) || resolved++ < 200);
}

/** Subscribe first, then reconcile the durable snapshot; events arriving during fetch win. */
export function useCapabilityJobs() {
  const [jobs, setJobs] = useState<CapabilityJob[]>([]);
  const [error, setError] = useState<string>();
  useEffect(() => {
    let alive = true;
    let stop: (() => void) | undefined;
    const observed = new Map<string, CapabilityJob>();
    let loading = true;
    void events.capabilityJobChanged
      .listen(({ payload }) => {
        if (!alive) return;
        if (loading) observed.set(payload.job.id, payload.job);
        setJobs((previous) =>
          limitResolvedHistory([payload.job, ...previous.filter((j) => j.id !== payload.job.id)]),
        );
      })
      .then(async (unlisten) => {
        if (!alive) {
          unlisten();
          return;
        }
        stop = unlisten;
        const saved = await api.listCapabilityJobs();
        if (alive) {
          setJobs(
            limitResolvedHistory([
              ...observed.values(),
              ...saved.filter((j) => !observed.has(j.id)),
            ]),
          );
        }
        loading = false;
        observed.clear();
      })
      .catch((e) => {
        if (alive) setError(errorMessage(e));
      });
    return () => {
      alive = false;
      stop?.();
    };
  }, []);
  return { jobs, error };
}
