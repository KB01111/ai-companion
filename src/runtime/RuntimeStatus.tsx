import { useAuiState } from "@assistant-ui/react";
import { useStore } from "@/lib/store";
import { runtimeProgress } from "./context-notices";

const engines: Record<string, string> = { harness: "Helios harness", prime: "Prime", pi: "Pi" };

const labels: Record<string, string> = {
  preparing: "Starting",
  running: "Working",
  draining: "Finishing",
  completed: "Finished",
  incomplete: "Stopped before completion",
  cancelled: "Cancelled",
  failed: "Failed",
  error: "Failed",
  unsaved: "Answer not saved",
};

/** Colour and motion for a phase or a helper's status: live pulses, the rest hold still. */
const tones: Record<string, "live" | "done" | "warn" | "fail"> = {
  preparing: "live",
  running: "live",
  draining: "live",
  completed: "done",
  incomplete: "warn",
  cancelled: "warn",
  unsaved: "warn",
  failed: "fail",
  error: "fail",
};

export function RuntimeStatus() {
  const id = useAuiState((s) => s.threadListItem.remoteId);
  const all = useStore(runtimeProgress);
  const progress = id ? all[id] : undefined;
  if (!progress) return null;
  const profile =
    progress.profileId === "coding"
      ? "Coding"
      : progress.profileId === "personal"
        ? "Personal"
        : progress.profileId;
  return (
    <section aria-label="Agent progress" className="runtime-status mb-3 text-xs">
      <p role="status" className="runtime-pill" data-tone={tones[progress.phase]}>
        <span aria-hidden className="status-dot" />
        {engines[progress.engine] ?? progress.engine} · {profile} · {labels[progress.phase]}
      </p>
      {progress.subagents.length > 0 && (
        <ul aria-label="Subagents" className="runtime-helpers">
          {progress.subagents.map((child) => (
            <li
              key={child.id}
              className="runtime-helper"
              data-nested={child.parentId ? "" : undefined}
              data-tone={tones[child.status]}
            >
              <span aria-hidden className="status-dot" />
              <span className="min-w-0">
                <span className="font-medium text-foreground/90">{child.name}</span>:{" "}
                {labels[child.status] ?? child.status}
                {child.note && <> — {child.note}</>}
                {child.durationMs !== null && <> ({(child.durationMs / 1000).toFixed(1)}s)</>}
              </span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
