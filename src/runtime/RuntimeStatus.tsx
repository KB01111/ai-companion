import { useAuiState } from "@assistant-ui/react";
import { useStore } from "@/lib/store";
import { runtimeProgress } from "./context-notices";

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
    <section aria-label="Agent progress" className="mb-3 text-xs text-muted-foreground">
      <p role="status">
        {progress.engine === "prime" ? "Prime" : progress.engine} · {profile} ·{" "}
        {labels[progress.phase]}
      </p>
      {progress.subagents.length > 0 && (
        <ul aria-label="Subagents" className="mt-1 space-y-1">
          {progress.subagents.map((child) => (
            <li key={child.id} className={child.parentId ? "ml-3" : undefined}>
              {child.name}: {labels[child.status] ?? child.status}
              {child.note && <> — {child.note}</>}
              {child.durationMs !== null && <> ({(child.durationMs / 1000).toFixed(1)}s)</>}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
